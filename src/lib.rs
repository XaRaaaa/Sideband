mod hub;
mod protocol;
mod store;

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    Router,
    extract::{
        Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    response::Response,
    routing::get,
};
use tokio::sync::mpsc;

use hub::Command;
use protocol::{Join, error};

pub fn router(database: impl AsRef<std::path::Path>) -> Result<Router, Box<dyn std::error::Error>> {
    let store = store::Store::open(database)?;
    Ok(Router::new()
        .route("/healthz", get(|| async { "ok\n" }))
        .route("/ws", get(upgrade))
        .with_state(hub::start(store)?))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    State(hub): State<mpsc::Sender<Command>>,
    Query(join): Query<Join>,
) -> Result<Response, (StatusCode, &'static str)> {
    join.validate()
        .map_err(|reason| (StatusCode::BAD_REQUEST, reason))?;
    Ok(ws
        .max_message_size(16384)
        .max_frame_size(16384)
        .on_upgrade(move |socket| session(socket, join, hub)))
}

async fn session(mut socket: WebSocket, join: Join, hub: mpsc::Sender<Command>) {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::channel(64);
    if hub.send(Command::Join(id, join, tx)).await.is_err() {
        return;
    }

    loop {
        let frame = tokio::select! {
            outbound = rx.recv() => match outbound {
                Some(json) => Message::Text(json),
                None => break,
            },
            inbound = socket.recv() => match inbound {
                Some(Ok(Message::Text(json))) => match serde_json::from_str(&json) {
                    Ok(input) => {
                        if hub.send(Command::Input(id, input)).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Err(_) => Message::Text(error("bad_input", "Unknown command or invalid JSON.")),
                },
                Some(Ok(Message::Binary(_))) => Message::Text(error("bad_input", "Send JSON text frames.")),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                _ => break,
            }
        };
        if socket.send(frame).await.is_err() {
            break;
        }
    }

    let _ = hub.send(Command::Leave(id)).await;
    let _ = socket.send(Message::Close(None)).await;
}

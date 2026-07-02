mod hub;
mod protocol;
mod session;
mod store;

use std::{path::Path, sync::Arc};

use axum::{
    Router,
    extract::{Query, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri, header},
    response::Response,
    routing::get,
};
use tokio::sync::{Semaphore, mpsc};

use hub::Command;
use protocol::Join;

#[derive(Clone)]
struct Server {
    hub: mpsc::Sender<Command>,
    slots: Arc<Semaphore>,
}

pub fn router(database: impl AsRef<Path>) -> Result<Router, Box<dyn std::error::Error>> {
    let store = store::Store::open(database)?;
    let server = Server {
        hub: hub::start(store)?,
        slots: Arc::new(Semaphore::new(256)),
    };
    Ok(Router::new()
        .route("/healthz", get(|| async { "ok\n" }))
        .route("/ws", get(upgrade))
        .with_state(server))
}

async fn upgrade(
    ws: WebSocketUpgrade,
    State(server): State<Server>,
    headers: HeaderMap,
    Query(join): Query<Join>,
) -> Result<Response, (StatusCode, &'static str)> {
    if !origin_allowed(&headers) {
        return Err((StatusCode::FORBIDDEN, "Origin does not match Host."));
    }
    join.validate()
        .map_err(|reason| (StatusCode::BAD_REQUEST, reason))?;
    let slot = server
        .slots
        .try_acquire_owned()
        .map_err(|_| (StatusCode::SERVICE_UNAVAILABLE, "All connections in use."))?;
    Ok(ws
        .max_message_size(16 * 1024)
        .max_frame_size(16 * 1024)
        .on_upgrade(move |socket| async move {
            let _slot = slot;
            session::run(socket, join, server.hub).await;
        }))
}

fn origin_allowed(headers: &HeaderMap) -> bool {
    // Browsers always send Origin. Command line WebSocket clients may omit it.
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Ok(uri) = Uri::try_from(origin.as_bytes()) else {
        return false;
    };
    let Some(host) = headers.get(header::HOST) else {
        return false;
    };
    matches!(uri.scheme_str(), Some("http" | "https"))
        && uri
            .authority()
            .is_some_and(|a| a.as_str().as_bytes().eq_ignore_ascii_case(host.as_bytes()))
}

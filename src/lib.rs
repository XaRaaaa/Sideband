mod hub;
mod protocol;
mod session;
mod store;
mod web;

use std::{path::Path, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Query, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, Uri, header},
    response::Response,
    routing::get,
    serve::ListenerExt,
};
use tokio::{
    net::TcpListener,
    sync::{Semaphore, mpsc, oneshot, watch},
    time::timeout,
};

use hub::Command;
use protocol::Join;

#[derive(Clone)]
struct Server {
    hub: mpsc::Sender<Command>,
    slots: Arc<Semaphore>,
    shutdown: watch::Receiver<()>,
}

pub async fn serve(
    listener: TcpListener,
    database: impl AsRef<Path>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let store = store::Store::open(database)?;
    let (stop, shutdown_rx) = watch::channel(());
    let (done, drained) = oneshot::channel();
    let server = Server {
        hub: hub::start(store, done)?,
        slots: Arc::new(Semaphore::new(256)),
        shutdown: shutdown_rx,
    };
    let app = Router::new()
        .merge(web::routes())
        .route("/healthz", get(health))
        .route("/ws", get(upgrade))
        .with_state(server);

    tracing::info!(addr = %listener.local_addr()?, "listening");
    let listener = listener.tap_io(|stream| {
        if let Err(err) = stream.set_nodelay(true) {
            tracing::warn!(%err, "could not enable TCP_NODELAY");
        }
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.await;
            tracing::info!("closing sockets");
            let _ = stop.send(());
        })
        .await?;
    // Upgrades outlive the HTTP server. All senders are gone once their
    // sessions have sent Leave, and the worker exits after the last command.
    drained.await?;
    Ok(())
}

async fn health(State(server): State<Server>) -> Result<Json<hub::Health>, StatusCode> {
    let (tx, rx) = oneshot::channel();
    let check = async {
        server.hub.send(Command::Health(tx)).await.ok()?;
        rx.await.ok()
    };
    match timeout(Duration::from_secs(2), check).await {
        Ok(Some(health)) => Ok(Json(health)),
        _ => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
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
            session::run(socket, join, server.hub, server.shutdown).await;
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

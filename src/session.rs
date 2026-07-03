use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use axum::extract::ws::{Message, WebSocket};
use tokio::{
    sync::{mpsc, watch},
    time::{Instant, MissedTickBehavior, interval_at, timeout},
};

use crate::{
    hub::Command,
    protocol::{Join, error},
};

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const HEARTBEAT: Duration = Duration::from_secs(25);
const WINDOW: Duration = Duration::from_secs(4);
const BURST: usize = 16;

#[derive(Default)]
struct RateLimit(VecDeque<Instant>);

impl RateLimit {
    fn admit(&mut self, now: Instant) -> bool {
        while self
            .0
            .front()
            .is_some_and(|t| now.duration_since(*t) >= WINDOW)
        {
            self.0.pop_front();
        }
        if self.0.len() >= BURST {
            return false;
        }
        self.0.push_back(now);
        true
    }
}

pub async fn run(
    mut socket: WebSocket,
    join: Join,
    hub: mpsc::Sender<Command>,
    mut shutdown: watch::Receiver<()>,
) {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::channel(64);
    if hub.send(Command::Join(id, join, tx)).await.is_err() {
        return;
    }

    let mut interval = interval_at(Instant::now() + HEARTBEAT, HEARTBEAT);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut awaiting_pong = false;
    let mut limit = RateLimit::default();

    loop {
        let frame = tokio::select! {
            _ = shutdown.changed() => break,
            _ = interval.tick() => {
                if awaiting_pong {
                    break;
                }
                awaiting_pong = true;
                Message::Ping(Default::default())
            }
            outbound = rx.recv() => match outbound {
                Some(json) => Message::Text(json),
                None => break,
            },
            inbound = socket.recv() => {
                let Some(Ok(message)) = inbound else { break };
                match message {
                    Message::Close(_) => break,
                    Message::Pong(_) => {
                        awaiting_pong = false;
                        continue;
                    }
                    Message::Ping(_) => continue, // tungstenite queues a pong
                    _ if !limit.admit(Instant::now()) => {
                        Message::Text(error("rate_limit", "Too many requests. Wait a few seconds."))
                    }
                    Message::Binary(_) => Message::Text(error("bad_input", "Send JSON text frames.")),
                    Message::Text(json) => match serde_json::from_str(&json) {
                        Ok(input) => {
                            if hub.send(Command::Input(id, input)).await.is_err() {
                                break;
                            }
                            continue;
                        }
                        Err(_) => Message::Text(error("bad_input", "Unknown command or invalid JSON.")),
                    }
                }
            }
        };
        if !matches!(timeout(WRITE_TIMEOUT, socket.send(frame)).await, Ok(Ok(()))) {
            break;
        }
    }

    let _ = hub.send(Command::Leave(id)).await;
    let _ = timeout(WRITE_TIMEOUT, socket.send(Message::Close(None))).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_window_slides_with_each_frame() {
        let start = Instant::now();
        let mut limit = RateLimit::default();
        assert!(limit.admit(start));
        for _ in 1..BURST {
            assert!(limit.admit(start + Duration::from_secs(1)));
        }
        assert!(!limit.admit(start + Duration::from_secs(3)));
        assert!(limit.admit(start + WINDOW));
        assert!(!limit.admit(start + WINDOW));
    }
}

//! Publish from eight sockets at once and check every receiver against the same
//! ordered transcript. Uses a new on-disk database and a loopback listener.

use std::{env, error::Error, net::SocketAddr, time::Duration};

use futures_util::{SinkExt, StreamExt, future::try_join_all};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::{Instant, timeout},
};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
type Client = WebSocketStream<TcpStream>;
const SENDERS: usize = 8;
const ROUNDS: usize = 12;

#[tokio::main]
async fn main() -> Result<()> {
    let count = env::args().nth(1).map_or(Ok(64), |arg| arg.parse())?;
    if !(SENDERS..=128).contains(&count) {
        return Err("expected a client count from 8 to 128".into());
    }
    timeout(Duration::from_secs(30), exercise(count)).await?
}

async fn read(client: &mut Client) -> Result<Value> {
    let frame = client.next().await.ok_or("socket closed early")??;
    Ok(serde_json::from_str(frame.to_text()?)?)
}

async fn connect(addr: SocketAddr, id: usize) -> Result<Client> {
    let stream = TcpStream::connect(addr).await?;
    stream.set_nodelay(true)?;
    let url = format!("ws://{addr}/ws?room=load&name=user{id}");
    let (mut client, _) = client_async(url, stream).await?;
    assert_eq!(read(&mut client).await?["type"], "welcome");
    Ok(client)
}

async fn wait_for_room(client: &mut Client, count: usize) -> Result<()> {
    loop {
        let event = read(client).await?;
        assert_eq!(event["type"], "presence");
        if event["names"].as_array().unwrap().len() == count {
            return Ok(());
        }
    }
}

async fn receive_round(client: &mut Client, round: usize) -> Result<Vec<Value>> {
    let mut events = Vec::with_capacity(SENDERS);
    for index in 0..SENDERS {
        let event = read(client).await?;
        assert_eq!(event["type"], "message");
        assert_eq!(event["id"], round * SENDERS + index + 1);
        assert_eq!(event["text"], format!("round {round}"));
        events.push(event);
    }
    Ok(events)
}

async fn exercise(count: usize) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let (stop, signal) = oneshot::channel();
    let server = tokio::spawn(sideband::serve(
        listener,
        dir.path().join("run.db"),
        async {
            let _ = signal.await;
        },
    ));

    let mut clients = Vec::with_capacity(count);
    for id in 0..count {
        clients.push(connect(addr, id).await?);
    }
    try_join_all(clients.iter_mut().map(|c| wait_for_room(c, count))).await?;

    let mut elapsed = Vec::new();
    for round in 0..ROUNDS {
        let frame = json!({"type":"say", "text":format!("round {round}")});
        let message = Message::text(frame.to_string());
        let start = Instant::now();
        try_join_all(
            clients[..SENDERS]
                .iter_mut()
                .map(|c| c.send(message.clone())),
        )
        .await?;
        let transcripts = try_join_all(clients.iter_mut().map(|c| receive_round(c, round))).await?;
        elapsed.push(start.elapsed());

        assert!(transcripts.iter().all(|events| *events == transcripts[0]));
        for id in 0..SENDERS {
            let name = format!("user{id}");
            assert!(transcripts[0].iter().any(|event| event["name"] == name));
        }
    }
    let _ = stop.send(());
    server.await??;
    elapsed.sort();
    println!(
        "{count} sockets, {} posts, {} ordered deliveries. Round median {:.2?}, slowest {:.2?}.",
        ROUNDS * SENDERS,
        ROUNDS * SENDERS * count,
        elapsed[ROUNDS / 2],
        elapsed[ROUNDS - 1],
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_publishers_agree_on_order() {
    timeout(Duration::from_secs(10), exercise(12))
        .await
        .unwrap()
        .unwrap();
}

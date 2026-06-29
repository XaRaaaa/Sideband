use std::{net::SocketAddr, time::Duration};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, sideband::router()).into_future());
    addr
}

async fn open(addr: SocketAddr, name: &str, room: &str) -> Client {
    let url = format!("ws://{addr}/ws?name={name}&room={room}");
    connect_async(url).await.unwrap().0
}

async fn next(client: &mut Client, kind: &str) -> Value {
    let frame = timeout(Duration::from_secs(3), client.next())
        .await
        .expect("timed out waiting for event")
        .unwrap()
        .unwrap();
    let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(value["type"], kind, "{value}");
    value
}

async fn join(addr: SocketAddr, name: &str, room: &str) -> Client {
    let mut client = open(addr, name, room).await;
    let welcome = next(&mut client, "welcome").await;
    assert_eq!(welcome["name"], name);
    assert_eq!(welcome["room"], room);
    next(&mut client, "presence").await;
    client
}

async fn say(client: &mut Client, text: &str) {
    let frame = json!({"type":"say", "text": text});
    client.send(Message::text(frame.to_string())).await.unwrap();
}

#[tokio::test]
async fn membership_and_delivery_are_scoped_to_one_room() {
    let addr = serve().await;
    let mut ada = join(addr, "Ada", "general").await;
    let mut bob = join(addr, "bob", "general").await;
    let mut other = join(addr, "Ada", "test").await;
    assert_eq!(
        next(&mut ada, "presence").await["names"],
        json!(["Ada", "bob"])
    );

    say(&mut bob, "  👋  ").await;
    let received = next(&mut ada, "message").await;
    assert_eq!(received["text"], "👋");
    assert_eq!(received["name"], "bob");
    assert_eq!(next(&mut bob, "message").await, received);

    // Use the second room's echo as a barrier instead of waiting for silence.
    say(&mut other, "isolated").await;
    assert_eq!(next(&mut other, "message").await["text"], "isolated");

    bob.close(None).await.unwrap();
    assert_eq!(next(&mut ada, "presence").await["names"], json!(["Ada"]));
    join(addr, "bob", "general").await;
}

#[tokio::test]
async fn a_failed_join_does_not_displace_the_original_session() {
    let addr = serve().await;
    let mut original = join(addr, "Kit", "general").await;
    let mut duplicate = open(addr, "kit", "general").await;
    assert_eq!(next(&mut duplicate, "error").await["code"], "name_taken");
    assert!(matches!(
        duplicate.next().await,
        Some(Ok(Message::Close(_)))
    ));
    say(&mut original, "still here").await;
    assert_eq!(next(&mut original, "message").await["name"], "Kit");
}

#[tokio::test]
async fn reject_bad_input_and_keep_the_socket_usable() {
    let addr = serve().await;
    let mut client = join(addr, "Kit", "general").await;
    for invalid in ["{", r#"{"type":"say","name":"Ada","text":"forged"}"#] {
        client.send(Message::text(invalid)).await.unwrap();
        assert_eq!(next(&mut client, "error").await["code"], "bad_input");
    }
    for invalid in ["  ", &"a".repeat(2001)] {
        say(&mut client, invalid).await;
        assert_eq!(next(&mut client, "error").await["code"], "bad_text");
    }
    say(&mut client, "ok").await;
    assert_eq!(next(&mut client, "message").await["text"], "ok");
}

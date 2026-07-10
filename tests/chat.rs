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
    tokio::spawn(sideband::serve(
        listener,
        ":memory:",
        std::future::pending(),
    ));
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

#[tokio::test]
async fn join_and_publish_race_never_loses_or_repeats_a_post() {
    let addr = serve().await;
    let mut author = join(addr, "Kit", "general").await;
    let (mut reader, _) = tokio::join!(
        open(addr, "Sam", "general"),
        say(&mut author, "during join"),
    );
    let welcome = next(&mut reader, "welcome").await;
    next(&mut reader, "presence").await;
    say(&mut author, "after join").await;

    let history = welcome["history"]["posts"].as_array().unwrap();
    let first = if history.is_empty() {
        next(&mut reader, "message").await
    } else {
        assert_eq!(history.len(), 1);
        history[0].clone()
    };
    assert_eq!(first["text"], "during join");
    let second = next(&mut reader, "message").await;
    assert_eq!(second["text"], "after join");
    assert!(second["id"].as_i64() > first["id"].as_i64());

    let request = json!({"type":"history", "before":second["id"]});
    reader
        .send(Message::text(request.to_string()))
        .await
        .unwrap();
    let page = next(&mut reader, "history").await;
    assert_eq!(page["posts"][0]["id"], first["id"]);
    assert_eq!(page["posts"].as_array().unwrap().len(), 1);
    assert_eq!(page["more"], false);
}

#[tokio::test]
async fn room_watchers_get_counts_but_no_cross_room_content() {
    let addr = serve().await;
    let mut watcher = join(addr, "watcher", "general").await;
    watcher
        .send(Message::text(r#"{"type":"watch_rooms"}"#))
        .await
        .unwrap();
    assert_eq!(next(&mut watcher, "rooms").await["rooms"]["general"], 1);
    let mut bee = join(addr, "bee", "hive").await;
    assert_eq!(next(&mut watcher, "rooms").await["rooms"]["hive"], 1);
    bee.send(Message::text(r#"{"type":"typing"}"#))
        .await
        .unwrap();
    say(&mut bee, "in the hive").await;
    next(&mut bee, "message").await;
    bee.close(None).await.unwrap();
    assert_eq!(next(&mut watcher, "rooms").await["rooms"]["hive"], 0);
}

#[tokio::test]
async fn typing_is_transient_and_search_is_literal_and_local() {
    let addr = serve().await;
    let mut speaker = join(addr, "Fox", "one").await;
    let mut listener = join(addr, "Owl", "one").await;
    next(&mut speaker, "presence").await;
    speaker
        .send(Message::text(r#"{"type":"typing"}"#))
        .await
        .unwrap();
    assert_eq!(next(&mut listener, "typing").await["name"], "Fox");
    for text in ["100% Rust", "rust", "50% rust"] {
        say(&mut speaker, text).await;
        next(&mut speaker, "message").await;
        next(&mut listener, "message").await;
    }
    let mut other = join(addr, "Fox", "two").await;
    say(&mut other, "20% Rust").await;
    next(&mut other, "message").await;
    listener
        .send(Message::text(r#"{"type":"search","query":"% rust"}"#))
        .await
        .unwrap();
    let results = next(&mut listener, "results").await;
    assert_eq!(results["posts"].as_array().unwrap().len(), 2);
    assert_eq!(results["posts"][0]["text"], "50% rust");
    assert_eq!(results["posts"][1]["text"], "100% Rust");
    say(&mut speaker, "end").await;
    next(&mut speaker, "message").await;
}

#[tokio::test]
async fn reject_cross_host_origins_and_invalid_names_before_upgrade() {
    use tokio_tungstenite::tungstenite::{Error, client::IntoClientRequest};

    let addr = serve().await;
    for (name, origin, status) in [
        ("kit", "https://elsewhere.example", 403),
        ("kit", "null", 403),
        ("bad%20name", &format!("http://{addr}"), 400),
    ] {
        let mut req = format!("ws://{addr}/ws?room=general&name={name}")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert("Origin", origin.parse().unwrap());
        let Error::Http(resp) = connect_async(req).await.unwrap_err() else {
            panic!("expected HTTP response");
        };
        assert_eq!(resp.status(), status);
    }
}

#[tokio::test]
async fn shutdown_closes_existing_sockets_and_history_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("chat.db");
    let mut post = Value::Null;
    for run in 1..=2 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, signal) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(sideband::serve(listener, db.clone(), async move {
            signal.await.unwrap();
        }));

        let mut client = open(addr, "Sam", "museum").await;
        let welcome = next(&mut client, "welcome").await;
        next(&mut client, "presence").await;
        if run == 1 {
            say(&mut client, "keep this").await;
            post = next(&mut client, "message").await;
            post.as_object_mut().unwrap().remove("type");
        } else {
            assert_eq!(welcome["history"]["posts"], json!([post]));
        }
        stop.send(()).unwrap();
        timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(client.next().await, Some(Ok(Message::Close(_)))));
    }
}

#[tokio::test]
async fn failed_writes_are_not_echoed_or_broadcast() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("failure.db");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, signal) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(sideband::serve(listener, path.clone(), async {
        let _ = signal.await;
    }));
    let mut writer = join(addr, "writer", "general").await;
    let mut reader = join(addr, "reader", "general").await;
    next(&mut writer, "presence").await;

    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_post AFTER INSERT ON posts
         BEGIN SELECT RAISE(ABORT, 'test rollback'); END;",
    )
    .unwrap();
    say(&mut writer, "rolled back").await;
    assert_eq!(next(&mut writer, "error").await["code"], "storage");
    db.execute_batch("DROP TRIGGER reject_post").unwrap();

    say(&mut writer, "committed").await;
    for client in [&mut reader, &mut writer] {
        let message = next(client, "message").await;
        assert_eq!(message["text"], "committed");
    }
    let mut late = open(addr, "late", "general").await;
    let welcome = next(&mut late, "welcome").await;
    assert_eq!(welcome["history"]["posts"].as_array().unwrap().len(), 1);
    assert_eq!(welcome["history"]["posts"][0]["text"], "committed");
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
}

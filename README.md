# Sideband

A small, room-based WebSocket server in Rust. Run `cargo run` and connect with
a WebSocket client such as [websocat](https://github.com/vi/websocat).

```sh
websocat 'ws://127.0.0.1:3000/ws?room=general&name=kit'
```

Send one JSON object per text frame.

```json
{"type":"say","text":"Can anyone hear me?"}
```

Join the same room under a second name to see the conversation. Each connection
gets a welcome, a list of everyone present, and a copy of every message
including its own. Names are reserved only while connected. There are no
accounts or private rooms.

Set `SIDEBAND_ADDR` to change the listening address. Run `cargo test` to exercise
the WebSocket protocol on ephemeral loopback ports.

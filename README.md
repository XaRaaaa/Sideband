# Sideband

A room-based WebSocket server with a browser client embedded in the binary.
Run `cargo run`, open [localhost:3000](http://localhost:3000) in two tabs and
send a message. Select your nickname to change it. The **+** next to Rooms
creates or joins a room.

You can also connect with [websocat](https://github.com/vi/websocat).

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

The welcome includes the last 50 messages in `history.posts`, oldest first.
If `history.more` is true, send `{"type":"history","before":42}` with your oldest
message ID. The cursor is exclusive. Sideband keeps the latest 1,000 messages per
room in `sideband.db`. Change the path with `SIDEBAND_DB` or use `:memory:` for
a disposable session.

## Check fan-out

```sh
cargo run --release --example fanout -- 64
```

This starts a second server on a random loopback port with a temporary on-disk
database. Eight clients publish together for twelve rounds. The check compares
every client's transcript, including the senders' own echoes, then shuts the
server down. The timer covers sending each burst through reading and decoding
its last copy. Use 8–128 sockets.

# Sideband

Sideband is a small chat server written in Rust. It serves its own web client
and stores up to 1,000 messages per room in SQLite.

## Try it locally

You'll need stable Rust and a C compiler. Cargo builds SQLite from source.

```sh
cargo run --locked
```

Open [127.0.0.1:3000](http://127.0.0.1:3000) in two tabs. Send a message from
one and click the pulse icon in the other to inspect the incoming JSON. Use
**+** to join a new room, **/** to search, and the pencil to change your name.

![Sideband showing an empty room and the welcome event in its WebSocket inspector](docs/room.png)

## Running the server

The release binary includes everything in `web/`. If you change the CSS or
JavaScript, rebuild the binary and restart the server.

```sh
cargo build --release --locked
./target/release/sideband
```

| Variable | Default | Use |
| --- | --- | --- |
| `SIDEBAND_ADDR` | `127.0.0.1:3000` | Socket address to listen on |
| `SIDEBAND_DB` | `sideband.db` | Writable SQLite path, or `:memory:` for an ephemeral session |
| `RUST_LOG` | `sideband=info` | Tracing filter |

**Anyone who can reach the server can read and write in every room.** Names
are temporary. For a shared deployment, put an authenticated TLS proxy in
front of the listener, preserve the original Host header and forward WebSocket
upgrades. Give the proxy an idle timeout longer than the 25-second ping
interval. Run one process per database.

`GET /healthz` asks the room worker for its session count, directory size and
number of posts committed since startup. It returns HTTP 503 if the worker
cannot respond within two seconds. Ctrl-C or SIGTERM closes upgraded sockets
and drains queued work.

## Talk to it directly

Connect with [websocat](https://github.com/vi/websocat) or another WebSocket client.

```sh
websocat 'ws://127.0.0.1:3000/ws?room=general&name=kit'
```

After `welcome` and `presence`, send one JSON object per line.

```json
{"type":"say","text":"Can anyone hear me?"}
```

The echoed `message` includes its database ID and UTC timestamp. See the
[wire protocol](docs/protocol.md) for paging, search, typing and room updates.

## Why one worker?

Suppose Kit joins while Sam sends a message. If we read history first and
subscribe Kit a moment later, Sam's message can slip through the gap.
Subscribing first can deliver the same message twice.

The [room worker](src/hub.rs) handles a join in one pass. It reads the last
page, queues it for Kit and adds Kit to the room before it handles another
command. Sam's message lands in the page or arrives over the live socket.

That simplicity costs us throughput. A slow SQLite write holds up all rooms.
A slow network connection is easier to handle. Each socket has its own queue,
and the worker drops the connection if all 64 slots fill up.

## Tests

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked --release --example fanout -- 64
```

The [fan-out check](examples/fanout.rs) starts a loopback server with a
temporary database. Eight clients publish together for twelve rounds. The
check fails if any two clients see different messages or a different order. With
64 sockets that's 6,144 deliveries. Time per round includes writing to disk,
delivery and JSON decoding by all clients. Try 8–128 sockets.

The browser uses [DM Sans](web/dm-sans.LICENSE) under the SIL Open Font License.

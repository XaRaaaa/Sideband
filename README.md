# Sideband

A Rust WebSocket chat server for small groups. One executable serves the rooms,
keeps the last 1,000 messages per room in SQLite and ships a browser client
with a live view of the protocol.

```sh
cargo run --locked
```

Open [127.0.0.1:3000](http://127.0.0.1:3000) in two tabs. Send a message from
one and click the pulse icon in the other to inspect the incoming JSON. Use
**+** to join a new room, **/** to search, and the pencil to change your name.

![Sideband showing an empty room and the welcome event in its WebSocket inspector](docs/room.png)

## Run it

Use stable Rust with a C compiler for bundled SQLite. The HTML, JavaScript,
illustrations and font are compiled into the executable. Rebuild after editing
`web/`.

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

## Delivery order

Axum handles HTTP and Tokio runs a task for each socket. A single worker
owns the SQLite connection, membership and delivery order. This puts a
history read and a live subscription in one queue. A post racing a join
can land in the initial page or arrive live, never both. A rollback reaches
only the sender as an error.

Each socket has a bounded outgoing queue. A slow reader gets disconnected
when its queue fills. Rejoining gives it a fresh page of committed messages.
The trade-off is that slow disk operations can delay every room. Membership
and broadcasts live in this process, so multiple replicas would split the
conversation.

## Check it

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked --release --example fanout -- 64
```

The [fan-out check](examples/fanout.rs) starts a loopback server with a
temporary database. Eight clients publish together for twelve rounds. Each
reader checks every ID, sender and message against the other readers. With
64 sockets that's 6,144 deliveries. Time per round includes writing to disk,
delivery and JSON decoding by all clients. Try 8–128 sockets.

The browser uses [DM Sans](web/dm-sans.LICENSE) under the SIL Open Font License.

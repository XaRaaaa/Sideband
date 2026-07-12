# WebSocket protocol

Open `/ws?room=general&name=kit` on the HTTP server. One connection belongs
to one room. To switch, close it and reconnect with the new room name.

- Room names match `[a-z0-9-]{1,32}`. Joining a new name creates a room. The
  directory starts with `general`, `off-topic`, `rust` and rooms with saved posts.
  Empty custom rooms stay listed until restart.
- Nicknames match `[A-Za-z0-9_-]{1,24}`. Uniqueness is case-insensitive within
  the room while the socket is connected.
- Invalid names fail before upgrade with HTTP 400. If present, the HTTP(S)
  Origin must have the same host and port as Host or the server returns 403.
  A full server returns 503.

## Joining a room

Each WebSocket text message carries one JSON object. Join an empty room as `kit`
and the server sends these two events first.

```jsonl
{"type":"welcome","room":"general","name":"kit","history":{"posts":[],"more":false}}
{"type":"presence","names":["kit"]}
```

Sending `{"type":"say","text":"hello"}` produces the same committed event for
everyone in the room, including the sender.

```json
{"type":"message","id":41,"sent_at":1751074835123,"name":"kit","text":"hello"}
```

Sort by ID. Rooms share one ID sequence, so a gap usually means someone
posted in another room. The server clock supplies `sent_at` in Unix milliseconds. History and
search results contain the same fields without `type`.

## Commands

| Send | Receive |
| --- | --- |
| `{"type":"say","text":"hello"}` | A `message` after commit. Leading and trailing whitespace is stripped. The result must contain 1–2,000 Unicode scalar values. |
| `{"type":"history","before":41}` | `{"type":"history","posts":[],"more":false}` with up to 50 posts strictly before the given ID, oldest first. |
| `{"type":"search","query":"hello"}` | `{"type":"results","query":"hello","posts":[]}` with the latest 25 hits, newest first. The query is a literal substring of 1–80 characters. SQLite folds ASCII case. |
| `{"type":"typing"}` | Other members see `{"type":"typing","name":"kit"}`. The browser clears the hint on a message, departure or after 3.8 seconds. |
| `{"type":"watch_rooms"}` | `{"type":"rooms","rooms":{"general":1,"off-topic":0,"rust":0}}` immediately and after membership changes. Each value counts connected users. |

Every join or leave replaces the room's `presence.names` list. Clients always
receive these snapshots for their own room. The directory subscription is
optional. Search and history responses go only to the requester.

## Reconnection

Say you last saw post 41 and the new `welcome.history` starts at 83.
If `more` is true, send `{"type":"history","before":83}`. Repeat with the
oldest ID on each page until you reach 41 or run out of pages. Merge by
ID. Once a room has more than 1,000 posts, older messages expire.

If the connection breaks before an echo arrives, the write might already
have committed. The browser leaves the draft in the tab and reloads history
before the user can send it again. The protocol has no idempotency key.

## Limits and errors

The server accepts 256 simultaneous sockets and 128 rooms. Incoming frames
and reassembled messages are limited to 16 KiB. A socket can submit 16 data
messages in a rolling four-second window. The server pings every 25 seconds
and expects a pong before the next ping. Browsers handle this automatically.
A write has a five-second deadline. Each outgoing queue holds 64 events.

```json
{"type":"error","code":"name_taken","message":"That name is in use in this room."}
```

| Code | Client action |
| --- | --- |
| `name_taken`, `room_limit` | The server closes this join. Choose another nickname or an existing room. |
| `bad_input`, `bad_text`, `bad_query` | Correct the command and keep using the socket. |
| `rate_limit` | Wait four seconds before retrying. |
| `storage` | The database operation failed. A failed join closes the connection. Established sessions stay open. |

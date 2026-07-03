use std::collections::{BTreeMap, BTreeSet};

use axum::extract::ws::Utf8Bytes;
use tokio::sync::{mpsc, oneshot};

use crate::protocol::{Event, Input, Join, error};
use crate::store::Store;

const MAX_ROOMS: usize = 128;

type Outbox = mpsc::Sender<Utf8Bytes>;

#[derive(serde::Serialize)]
pub struct Health {
    sessions: usize,
    rooms: usize,
    published: u64,
}

pub enum Command {
    Health(oneshot::Sender<Health>),
    Join(u64, Join, Outbox),
    Input(u64, Input),
    Leave(u64),
}

struct Peer {
    room: String,
    name: String,
    outbox: Outbox,
    watching: bool,
}

struct Hub {
    store: Store,
    rooms: BTreeMap<String, usize>,
    peers: BTreeMap<u64, Peer>,
    dropped: Vec<u64>,
    published: u64,
}

pub fn start(
    store: Store,
    done: oneshot::Sender<()>,
) -> Result<mpsc::Sender<Command>, Box<dyn std::error::Error + Send + Sync>> {
    let (tx, mut rx) = mpsc::channel(256);
    let mut hub = Hub::new(store)?;
    // The thread owns the connection. No SQLite calls run on the async executor.
    std::thread::Builder::new()
        .name("room-hub".into())
        .spawn(move || {
            while let Some(command) = rx.blocking_recv() {
                hub.handle(command);
            }
            drop(hub);
            let _ = done.send(());
        })?;
    Ok(tx)
}

impl Hub {
    fn new(store: Store) -> rusqlite::Result<Self> {
        let mut rooms = BTreeMap::from([
            ("general".into(), 0),
            ("rust".into(), 0),
            ("off-topic".into(), 0),
        ]);
        rooms.extend(store.rooms()?.into_iter().map(|name| (name, 0)));
        Ok(Self {
            store,
            rooms,
            peers: BTreeMap::new(),
            dropped: Vec::new(),
            published: 0,
        })
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Health(reply) => {
                let _ = reply.send(Health {
                    sessions: self.peers.len(),
                    rooms: self.rooms.len(),
                    published: self.published,
                });
            }
            Command::Join(id, join, outbox) => self.join(id, join, outbox),
            Command::Input(id, input) => {
                if let Err(err) = self.input(id, input) {
                    self.reply(id, storage_error(err));
                }
            }
            Command::Leave(id) => self.dropped.push(id),
        }

        // A full outbox is a disconnect. Updating the roster can expose another
        // slow reader, so drain the entire set before taking the next command.
        while !self.dropped.is_empty() {
            let rooms: BTreeSet<_> = self
                .dropped
                .drain(..)
                .filter_map(|id| self.peers.remove(&id).map(|p| p.room))
                .collect();
            if !rooms.is_empty() {
                for room in rooms {
                    self.presence(&room);
                }
                self.directory();
            }
        }
    }

    fn join(&mut self, id: u64, Join { room, name }: Join, outbox: Outbox) {
        if self
            .peers
            .values()
            .any(|p| p.room == room && p.name.eq_ignore_ascii_case(&name))
        {
            let _ = outbox.try_send(error("name_taken", "That name is in use in this room."));
            return;
        }
        if self.rooms.len() >= MAX_ROOMS && !self.rooms.contains_key(&room) {
            let _ = outbox.try_send(error(
                "room_limit",
                "The directory is full. Join an existing room.",
            ));
            return;
        }
        let history = match self.store.page(&room, i64::MAX) {
            Ok(page) => page,
            Err(err) => {
                let _ = outbox.try_send(storage_error(err));
                return;
            }
        };
        let welcome = Event::Welcome {
            history,
            room: &room,
            name: &name,
        };
        if outbox.try_send(welcome.encode()).is_ok() {
            self.peers.insert(
                id,
                Peer {
                    room: room.clone(),
                    name,
                    outbox,
                    watching: false,
                },
            );
            self.presence(&room);
            self.directory();
        }
    }

    fn input(&mut self, id: u64, input: Input) -> rusqlite::Result<()> {
        let Some(peer) = self.peers.get_mut(&id) else {
            return Ok(());
        };
        match input {
            Input::Say { text } => {
                let text = text.trim();
                if text.is_empty() || text.chars().count() > 2000 {
                    self.reply(id, error("bad_text", "Send 1–2000 characters."));
                    return Ok(());
                }
                let post = self.store.append(&peer.room, &peer.name, text)?;
                self.published += 1;
                let room = peer.room.clone();
                self.broadcast(Event::Message { post }.encode(), |p| p.room == room);
            }
            Input::History { before } => {
                let page = self.store.page(&peer.room, before)?;
                self.reply(id, Event::History { page }.encode());
            }
            Input::Search { query } => {
                let query = query.trim();
                if query.is_empty() || query.chars().count() > 80 {
                    self.reply(id, error("bad_query", "Search for 1–80 characters."));
                    return Ok(());
                }
                let posts = self.store.search(&peer.room, query)?;
                self.reply(id, Event::Results { query, posts }.encode());
            }
            Input::Typing => {
                let (room, name) = (peer.room.clone(), peer.name.clone());
                self.broadcast(Event::Typing { name: &name }.encode(), |p| {
                    p.room == room && p.name != name
                });
            }
            Input::WatchRooms => {
                peer.watching = true;
                self.reply(id, Event::Rooms { rooms: &self.rooms }.encode());
            }
        }
        Ok(())
    }

    fn reply(&mut self, id: u64, body: Utf8Bytes) {
        if self.peers[&id].outbox.try_send(body).is_err() {
            self.dropped.push(id);
        }
    }

    fn presence(&mut self, room: &str) {
        let mut names: Vec<_> = self
            .peers
            .values()
            .filter(|p| p.room == room)
            .map(|p| p.name.as_str())
            .collect();
        names.sort_unstable();
        self.rooms.insert(room.to_owned(), names.len());
        self.broadcast(Event::Presence { names }.encode(), |p| p.room == room);
    }

    fn directory(&mut self) {
        let body = Event::Rooms { rooms: &self.rooms }.encode();
        self.broadcast(body, |p| p.watching);
    }

    fn broadcast(&mut self, body: Utf8Bytes, matches: impl Fn(&Peer) -> bool) {
        for (&id, peer) in &self.peers {
            if matches(peer) && peer.outbox.try_send(body.clone()).is_err() {
                self.dropped.push(id);
            }
        }
    }
}

fn storage_error(err: rusqlite::Error) -> Utf8Bytes {
    tracing::error!(%err, "history unavailable");
    error("storage", "Could not access room history.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_outbox_evicts_only_its_owner_and_revises_presence() {
        let mut hub = Hub::new(Store::open(":memory:").unwrap()).unwrap();
        let (fast, mut inbox) = mpsc::channel(8);
        let (slow, _stalled) = mpsc::channel(2);
        for (id, name, sender) in [(1, "fast", fast), (2, "slow", slow)] {
            let join = Join {
                room: "general".into(),
                name: name.into(),
            };
            hub.handle(Command::Join(id, join, sender));
        }
        assert_eq!(hub.rooms["general"], 2);
        hub.handle(Command::Input(
            1,
            Input::Say {
                text: "hello".into(),
            },
        ));
        assert_eq!(hub.rooms["general"], 1);
        assert!(!hub.peers.contains_key(&2));
        let events: Vec<serde_json::Value> = std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|json| serde_json::from_str(&json).unwrap())
            .collect();
        assert_eq!(events[3]["text"], "hello");
        assert_eq!(events[4]["names"], serde_json::json!(["fast"]));
    }
}

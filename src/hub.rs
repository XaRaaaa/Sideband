use std::collections::{BTreeMap, BTreeSet};

use axum::extract::ws::Utf8Bytes;
use tokio::sync::mpsc;

use crate::protocol::{Event, Input, Join, error};
use crate::store::Store;

type Outbox = mpsc::Sender<Utf8Bytes>;

pub enum Command {
    Join(u64, Join, Outbox),
    Input(u64, Input),
    Leave(u64),
}

struct Peer {
    room: String,
    name: String,
    outbox: Outbox,
}

struct Hub {
    store: Store,
    peers: BTreeMap<u64, Peer>,
    dropped: Vec<u64>,
}

pub fn start(store: Store) -> std::io::Result<mpsc::Sender<Command>> {
    let (tx, mut rx) = mpsc::channel(256);
    // The thread owns the connection. No SQLite calls run on the async executor.
    std::thread::Builder::new()
        .name("room-hub".into())
        .spawn(move || {
            let mut hub = Hub {
                store,
                peers: BTreeMap::new(),
                dropped: Vec::new(),
            };
            while let Some(command) = rx.blocking_recv() {
                hub.handle(command);
            }
        })?;
    Ok(tx)
}

impl Hub {
    fn handle(&mut self, command: Command) {
        match command {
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
            for room in rooms {
                self.presence(&room);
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
                },
            );
            self.presence(&room);
        }
    }

    fn input(&mut self, id: u64, input: Input) -> rusqlite::Result<()> {
        let Some(peer) = self.peers.get(&id) else {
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
                self.broadcast(&peer.room.clone(), Event::Message { post }.encode());
            }
            Input::History { before } => {
                let page = self.store.page(&peer.room, before)?;
                self.reply(id, Event::History { page }.encode());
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
        self.broadcast(room, Event::Presence { names }.encode());
    }

    fn broadcast(&mut self, room: &str, body: Utf8Bytes) {
        for (&id, peer) in &self.peers {
            if peer.room == room && peer.outbox.try_send(body.clone()).is_err() {
                self.dropped.push(id);
            }
        }
    }
}

fn storage_error(err: rusqlite::Error) -> Utf8Bytes {
    tracing::error!(%err, "history unavailable");
    error("storage", "Could not access room history.")
}

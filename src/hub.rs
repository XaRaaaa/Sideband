use std::collections::{BTreeMap, BTreeSet};

use axum::extract::ws::Utf8Bytes;
use tokio::sync::mpsc;

use crate::protocol::{Event, Input, Join, error};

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

#[derive(Default)]
struct Hub {
    peers: BTreeMap<u64, Peer>,
    dropped: Vec<u64>,
}

pub fn start() -> mpsc::Sender<Command> {
    let (tx, mut rx) = mpsc::channel(256);
    tokio::spawn(async move {
        let mut hub = Hub::default();
        while let Some(command) = rx.recv().await {
            hub.handle(command);
        }
    });
    tx
}

impl Hub {
    fn handle(&mut self, command: Command) {
        match command {
            Command::Join(id, join, outbox) => self.join(id, join, outbox),
            Command::Input(id, Input::Say { text }) => self.say(id, text.trim()),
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
        let welcome = Event::Welcome {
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

    fn say(&mut self, id: u64, text: &str) {
        let Some(peer) = self.peers.get(&id) else {
            return;
        };
        if text.is_empty() || text.chars().count() > 2000 {
            if peer
                .outbox
                .try_send(error("bad_text", "Send 1–2000 characters."))
                .is_err()
            {
                self.dropped.push(id);
            }
            return;
        }
        let body = Event::Message {
            name: &peer.name,
            text,
        }
        .encode();
        self.broadcast(&peer.room.clone(), body);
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

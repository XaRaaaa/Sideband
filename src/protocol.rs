use std::collections::BTreeMap;

use crate::store::{Page, Post};
use axum::extract::ws::Utf8Bytes;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct Join {
    pub name: String,
    pub room: String,
}

impl Join {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=24).contains(&self.name.len())
            || !self
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("Use 1–24 letters, digits, underscores or hyphens for your name.");
        }
        if !(1..=32).contains(&self.room.len())
            || !self
                .room
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err("Use 1–32 lowercase letters, digits or hyphens for the room.");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    Say { text: String },
    History { before: i64 },
    WatchRooms,
    Typing,
    Search { query: String },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event<'a> {
    Welcome {
        room: &'a str,
        name: &'a str,
        history: Page,
    },
    History {
        #[serde(flatten)]
        page: Page,
    },
    Presence {
        names: Vec<&'a str>,
    },
    Message {
        #[serde(flatten)]
        post: Post,
    },
    Rooms {
        rooms: &'a BTreeMap<String, usize>,
    },
    Typing {
        name: &'a str,
    },
    Results {
        query: &'a str,
        posts: Vec<Post>,
    },
    Error {
        code: &'static str,
        message: &'static str,
    },
}

impl Event<'_> {
    pub fn encode(&self) -> Utf8Bytes {
        serde_json::to_string(self)
            .expect("event is JSON serializable")
            .into()
    }
}

pub fn error(code: &'static str, message: &'static str) -> Utf8Bytes {
    Event::Error { code, message }.encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_slugs_are_safe_to_share_in_urls() {
        let mut join = Join {
            name: "Ada_2".into(),
            room: "rust-101".into(),
        };
        assert!(join.validate().is_ok());
        for invalid in ["", "a&b", "New", "../general", "a b", &"a".repeat(33)] {
            join.room = invalid.into();
            assert!(join.validate().is_err());
        }
    }
}

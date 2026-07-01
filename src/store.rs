use std::{path::Path, time::Duration};

use rusqlite::{Connection, Result, Row, params};
use serde::Serialize;

const PAGE_SIZE: usize = 50;
const RETAIN: i64 = 1000;

#[derive(Debug, Serialize)]
pub struct Post {
    pub id: i64,
    pub sent_at: i64,
    name: String,
    text: String,
}

impl Post {
    fn read(row: &Row<'_>) -> Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            sent_at: row.get(1)?,
            name: row.get(2)?,
            text: row.get(3)?,
        })
    }
}

#[derive(Serialize)]
pub struct Page {
    pub posts: Vec<Post>,
    pub more: bool,
}

pub struct Store(Connection);

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS posts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                room TEXT NOT NULL,
                name TEXT NOT NULL,
                text TEXT NOT NULL,
                sent_at INTEGER NOT NULL DEFAULT (CAST(unixepoch('subsec') * 1000 AS INTEGER))
             );
             CREATE INDEX IF NOT EXISTS posts_by_room ON posts(room, id);",
        )?;
        Ok(Self(db))
    }

    pub fn append(&mut self, room: &str, name: &str, text: &str) -> Result<Post> {
        let tx = self.0.transaction()?;
        let post = tx
            .prepare_cached(
                "INSERT INTO posts (room, name, text) VALUES (?1, ?2, ?3)
             RETURNING id, sent_at, name, text",
            )?
            .query_row([room, name, text], Post::read)?;
        tx.prepare_cached(
            "DELETE FROM posts WHERE room = ?1 AND id <= (
                SELECT id FROM posts WHERE room = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2
             )",
        )?
        .execute(params![room, RETAIN])?;
        tx.commit()?;
        Ok(post)
    }

    pub fn rooms(&self) -> Result<Vec<String>> {
        self.0
            .prepare("SELECT DISTINCT room FROM posts")?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    pub fn search(&self, room: &str, query: &str) -> Result<Vec<Post>> {
        self.0
            .prepare_cached(
                "SELECT id, sent_at, name, text FROM posts
             WHERE room = ?1 AND instr(lower(text), lower(?2)) > 0
             ORDER BY id DESC LIMIT 25",
            )?
            .query_map([room, query], Post::read)?
            .collect()
    }

    pub fn page(&self, room: &str, before: i64) -> Result<Page> {
        let mut stmt = self.0.prepare_cached(
            "SELECT id, sent_at, name, text FROM posts
             WHERE room = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let mut posts = stmt
            .query_map(params![room, before, PAGE_SIZE as i64 + 1], Post::read)?
            .collect::<Result<Vec<_>>>()?;
        let more = posts.len() > PAGE_SIZE;
        posts.truncate(PAGE_SIZE);
        posts.reverse();
        Ok(Page { posts, more })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_chronological_and_exclude_the_cursor() -> Result<()> {
        let mut store = Store::open(":memory:")?;
        for _ in 0..=PAGE_SIZE {
            store.append("a", "me", "first")?;
            store.append("b", "you", "second")?;
        }
        let recent = store.page("a", i64::MAX)?;
        assert_eq!(recent.posts.len(), PAGE_SIZE);
        assert!(recent.more);
        assert_eq!(recent.posts[0].id, 3);
        assert!(
            recent
                .posts
                .windows(2)
                .all(|pair| pair[1].id == pair[0].id + 2)
        );
        let oldest = store.page("a", recent.posts[0].id)?;
        assert!(!oldest.more);
        assert_eq!(oldest.posts.len(), 1);
        assert_eq!(oldest.posts[0].id, 1);
        Ok(())
    }

    #[test]
    fn traffic_in_one_room_cannot_expire_another_rooms_posts() -> Result<()> {
        let mut store = Store::open(":memory:")?;
        store.append("quiet", "fox", "hello")?;
        for _ in 0..RETAIN + 2 {
            store.append("noisy", "owl", "hoot")?;
        }
        let first = store.page("noisy", 5)?;
        assert_eq!(first.posts.len(), 1);
        assert_eq!(first.posts[0].id, 4);
        assert_eq!(store.page("quiet", i64::MAX)?.posts[0].id, 1);
        Ok(())
    }
}

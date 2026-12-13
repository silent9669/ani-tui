//! What has been watched, favourites and cached posters, in SQLite. The
//! tables are the ones earlier versions created, so history carries over.

use crate::providers::Anime;
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;

pub struct Database {
    conn: Mutex<Connection>,
}

/// Where a show was left: one row per show and source.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    /// `provider:id`, see [`key`].
    pub key: String,
    pub provider: String,
    pub title: String,
    pub cover_url: String,
    pub episode: u32,
    pub position: u64,
    pub duration: u64,
    pub updated_at: DateTime<Utc>,
}

impl History {
    /// Rebuilds the show this row is about.
    pub fn anime(&self) -> Anime {
        anime_from(&self.key, &self.provider, &self.title, &self.cover_url)
    }

    /// Stopped part way, worth resuming from `position`.
    pub fn resumable(&self) -> bool {
        self.position > 30 && self.duration > 0 && self.position * 10 < self.duration * 9
    }

    /// How far into the episode, 0 to 1.
    pub fn progress(&self) -> f64 {
        if self.duration == 0 {
            return 0.0;
        }
        (self.position as f64 / self.duration as f64).clamp(0.0, 1.0)
    }
}

/// The database key for a show on one source.
pub fn key(anime: &Anime) -> String {
    format!("{}:{}", anime.provider, anime.id)
}

fn anime_from(key: &str, provider: &str, title: &str, cover_url: &str) -> Anime {
    let id = key.strip_prefix(&format!("{provider}:")).unwrap_or(key);
    let mut anime = Anime::new(provider, id, title);
    anime.cover_url = cover_url.to_string();
    anime
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS watch_history (
    anime_id TEXT PRIMARY KEY, provider TEXT NOT NULL, title TEXT NOT NULL, cover_url TEXT NOT NULL,
    episode_number INTEGER NOT NULL, episode_title TEXT, position_seconds INTEGER NOT NULL,
    total_seconds INTEGER NOT NULL, updated_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS image_cache (
    id TEXT PRIMARY KEY, url TEXT UNIQUE NOT NULL, data BLOB NOT NULL, accessed_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS favorites (
    anime_id TEXT PRIMARY KEY, provider TEXT NOT NULL, title TEXT NOT NULL, cover_url TEXT NOT NULL,
    added_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS watched_episodes (
    anime_id TEXT NOT NULL, episode_number INTEGER NOT NULL, PRIMARY KEY (anime_id, episode_number));
CREATE INDEX IF NOT EXISTS idx_watch_history_updated ON watch_history(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_image_cache_accessed ON image_cache(accessed_at);
";

impl Database {
    pub fn open_default() -> Result<Self> {
        Self::open(&crate::paths::database_file().context("No data directory on this system")?)
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn =
            Connection::open(path).with_context(|| format!("Could not open {}", path.display()))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn with<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        Ok(work(&conn)?)
    }

    pub fn save_history(&self, entry: &History) -> Result<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO watch_history (anime_id, provider, title, cover_url, episode_number,
                 episode_title, position_seconds, total_seconds, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8)",
                params![entry.key, entry.provider, entry.title, entry.cover_url, entry.episode, entry.position, entry.duration, entry.updated_at.to_rfc3339()],
            )
            .map(drop)
        })
    }

    /// Newest first.
    pub fn history(&self, limit: usize) -> Result<Vec<History>> {
        self.with(|conn| {
            let mut statement = conn.prepare(
                "SELECT anime_id, provider, title, cover_url, episode_number, position_seconds, total_seconds, updated_at
                 FROM watch_history ORDER BY updated_at DESC LIMIT ?1",
            )?;
            let rows = statement.query_map([limit], |row| {
                Ok(History {
                    key: row.get(0)?,
                    provider: row.get(1)?,
                    title: row.get(2)?,
                    cover_url: row.get(3)?,
                    episode: row.get(4)?,
                    position: row.get(5)?,
                    duration: row.get(6)?,
                    updated_at: row.get::<_, String>(7)?.parse().unwrap_or_else(|_| Utc::now()),
                })
            })?;
            rows.collect()
        })
    }

    pub fn remove_history(&self, key: &str) -> Result<()> {
        self.with(|conn| {
            conn.execute("DELETE FROM watch_history WHERE anime_id = ?1", [key])
                .map(drop)
        })
    }

    pub fn set_watched(&self, key: &str, episode: u32, watched: bool) -> Result<()> {
        let sql = if watched {
            "INSERT OR IGNORE INTO watched_episodes (anime_id, episode_number) VALUES (?1, ?2)"
        } else {
            "DELETE FROM watched_episodes WHERE anime_id = ?1 AND episode_number = ?2"
        };
        self.with(|conn| conn.execute(sql, params![key, episode]).map(drop))
    }

    pub fn watched(&self, key: &str) -> Result<Vec<u32>> {
        self.with(|conn| {
            let mut statement =
                conn.prepare("SELECT episode_number FROM watched_episodes WHERE anime_id = ?1")?;
            let rows = statement.query_map([key], |row| row.get(0))?;
            rows.collect()
        })
    }

    pub fn set_favorite(&self, anime: &Anime, favorite: bool) -> Result<()> {
        let key = key(anime);
        self.with(|conn| {
            if favorite {
                conn.execute(
                    "INSERT OR REPLACE INTO favorites (anime_id, provider, title, cover_url, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![key, anime.provider, anime.title, anime.cover_url, Utc::now().to_rfc3339()],
                )
            } else {
                conn.execute("DELETE FROM favorites WHERE anime_id = ?1", [&key])
            }
            .map(drop)
        })
    }

    pub fn is_favorite(&self, key: &str) -> Result<bool> {
        self.with(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM favorites WHERE anime_id = ?1",
                [key],
                |row| row.get::<_, i64>(0),
            )
            .map(|n| n > 0)
        })
    }

    /// Newest first.
    pub fn favorites(&self, limit: usize) -> Result<Vec<Anime>> {
        self.with(|conn| {
            let mut statement = conn.prepare("SELECT anime_id, provider, title, cover_url FROM favorites ORDER BY added_at DESC LIMIT ?1")?;
            let rows = statement.query_map([limit], |row| {
                Ok(anime_from(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?, &row.get::<_, String>(2)?, &row.get::<_, String>(3)?))
            })?;
            rows.collect()
        })
    }

    pub fn cached_image(&self, url: &str) -> Result<Option<Vec<u8>>> {
        self.with(|conn| {
            let data = conn
                .query_row("SELECT data FROM image_cache WHERE id = ?1", [url], |row| {
                    row.get(0)
                })
                .optional()?;
            if data.is_some() {
                conn.execute(
                    "UPDATE image_cache SET accessed_at = ?1 WHERE id = ?2",
                    params![Utc::now().to_rfc3339(), url],
                )?;
            }
            Ok(data)
        })
    }

    pub fn cache_image(&self, url: &str, data: &[u8]) -> Result<()> {
        self.with(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO image_cache (id, url, data, accessed_at) VALUES (?1, ?1, ?2, ?3)",
                params![url, data, Utc::now().to_rfc3339()],
            )
            .map(drop)
        })
    }

    /// Drops the least recently used posters once the cache passes `megabytes`.
    pub fn prune_images(&self, megabytes: u64) -> Result<()> {
        self.with(|conn| {
            let size: i64 = conn.query_row("SELECT COALESCE(SUM(LENGTH(data)), 0) FROM image_cache", [], |row| row.get(0))?;
            let limit = (megabytes * 1024 * 1024) as i64;
            if size > limit {
                let average: i64 = conn.query_row("SELECT COALESCE(AVG(LENGTH(data)), 1) FROM image_cache", [], |row| row.get::<_, f64>(0).map(|a| a.max(1.0) as i64))?;
                let excess = (size - limit) / average + 1;
                conn.execute("DELETE FROM image_cache WHERE id IN (SELECT id FROM image_cache ORDER BY accessed_at ASC LIMIT ?1)", [excess])?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, minutes_ago: i64) -> History {
        History {
            key: key.into(),
            provider: "Miruro".into(),
            title: "Frieren".into(),
            cover_url: "https://c".into(),
            episode: 3,
            position: 600,
            duration: 1400,
            updated_at: Utc::now() - chrono::Duration::minutes(minutes_ago),
        }
    }

    #[test]
    fn history_watched_and_favourites() {
        let db = Database::in_memory().unwrap();
        db.save_history(&entry("Miruro:a", 10)).unwrap();
        db.save_history(&entry("Miruro:b", 1)).unwrap();
        let history = db.history(10).unwrap();
        assert_eq!(
            history.iter().map(|h| h.key.as_str()).collect::<Vec<_>>(),
            ["Miruro:b", "Miruro:a"]
        );
        assert_eq!(history[0].anime().id, "b");
        assert!(history[0].resumable());
        db.remove_history("Miruro:b").unwrap();
        assert_eq!(db.history(10).unwrap().len(), 1);

        db.set_watched("Miruro:a", 1, true).unwrap();
        db.set_watched("Miruro:a", 2, true).unwrap();
        db.set_watched("Miruro:a", 1, false).unwrap();
        assert_eq!(db.watched("Miruro:a").unwrap(), [2]);

        let anime = history[1].anime();
        db.set_favorite(&anime, true).unwrap();
        assert!(db.is_favorite(&key(&anime)).unwrap());
        assert_eq!(db.favorites(5).unwrap(), std::slice::from_ref(&anime));
        db.set_favorite(&anime, false).unwrap();
        assert!(db.favorites(5).unwrap().is_empty());
    }

    #[test]
    fn image_cache_prunes_oldest() {
        let db = Database::in_memory().unwrap();
        db.cache_image("https://a", &vec![1; 600 * 1024]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        db.cache_image("https://b", &vec![2; 600 * 1024]).unwrap();
        assert_eq!(db.cached_image("https://b").unwrap().unwrap()[0], 2);
        db.prune_images(1).unwrap();
        assert!(db.cached_image("https://a").unwrap().is_none());
        assert!(db.cached_image("https://b").unwrap().is_some());
    }
}

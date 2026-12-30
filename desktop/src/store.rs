use crate::model::{Entry, Notebook, Record, now};
use crate::tags::retag;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub type Result<T> = rusqlite::Result<T>;

/// What the server last confirmed about an entry or a notebook. A record whose hash differs has changed on this PC.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub id: String,
    pub rev: i64,
    pub hash: String,
    pub last_edited_by: String,
    pub has_history: bool,
}

/// This PC's copy of the diary, in one encrypted file.
pub struct Store {
    db: Mutex<Connection>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS notebooks (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL, icon TEXT NOT NULL, color_hex TEXT NOT NULL,
  created_at INTEGER NOT NULL, is_default INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS entries (
  id TEXT PRIMARY KEY, title TEXT NOT NULL, content TEXT NOT NULL, notebook_id TEXT NOT NULL, tags TEXT NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, location_name TEXT, latitude REAL, longitude REAL,
  mood_emoji TEXT, color_hex TEXT NOT NULL, photo_count INTEGER NOT NULL, is_pinned INTEGER NOT NULL,
  is_favorite INTEGER NOT NULL, is_archived INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_state (
  kind TEXT NOT NULL, id TEXT NOT NULL, rev INTEGER NOT NULL, hash TEXT NOT NULL,
  last_edited_by TEXT NOT NULL, has_history INTEGER NOT NULL, PRIMARY KEY (kind, id)
);
CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL);
PRAGMA user_version = 1;
";

/// A record that has a table of its own.
pub trait Stored: Record {
    const TABLE: &'static str;
    fn read(row: &Row) -> Result<Self>;
    fn write(&self, db: &Connection) -> Result<()>;
}

impl Stored for Notebook {
    const TABLE: &'static str = "notebooks";

    fn read(row: &Row) -> Result<Self> {
        Ok(Notebook {
            id: row.get("id")?,
            name: row.get("name")?,
            description: row.get("description")?,
            icon: row.get("icon")?,
            color_hex: row.get("color_hex")?,
            created_at: row.get("created_at")?,
            is_default: row.get("is_default")?,
        })
    }

    fn write(&self, db: &Connection) -> Result<()> {
        db.prepare_cached("INSERT OR REPLACE INTO notebooks VALUES (?, ?, ?, ?, ?, ?, ?)")?.execute(params![
            self.id, self.name, self.description, self.icon, self.color_hex, self.created_at, self.is_default
        ])?;
        Ok(())
    }
}

impl Stored for Entry {
    const TABLE: &'static str = "entries";

    fn read(row: &Row) -> Result<Self> {
        let tags: String = row.get("tags")?;
        Ok(Entry {
            id: row.get("id")?,
            title: row.get("title")?,
            content: row.get("content")?,
            notebook_id: row.get("notebook_id")?,
            tags: serde_json::from_str(&tags).unwrap_or_default(),
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            location_name: row.get("location_name")?,
            latitude: row.get("latitude")?,
            longitude: row.get("longitude")?,
            mood_emoji: row.get("mood_emoji")?,
            color_hex: row.get("color_hex")?,
            photo_count: row.get("photo_count")?,
            is_pinned: row.get("is_pinned")?,
            is_favorite: row.get("is_favorite")?,
            is_archived: row.get("is_archived")?,
        })
    }

    fn write(&self, db: &Connection) -> Result<()> {
        let tags = serde_json::to_string(&self.tags).expect("tags are always valid JSON");
        db.prepare_cached("INSERT OR REPLACE INTO entries VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)")?
            .execute(params![
                self.id, self.title, self.content, self.notebook_id, tags, self.created_at, self.updated_at,
                self.location_name, self.latitude, self.longitude, self.mood_emoji, self.color_hex, self.photo_count,
                self.is_pinned, self.is_favorite, self.is_archived
            ])?;
        Ok(())
    }
}

pub fn get<T: Stored>(db: &Connection, id: &str) -> Result<Option<T>> {
    db.prepare_cached(&format!("SELECT * FROM {} WHERE id = ?", T::TABLE))?.query_row([id], T::read).optional()
}

pub fn delete<T: Stored>(db: &Connection, id: &str) -> Result<()> {
    db.execute(&format!("DELETE FROM {} WHERE id = ?", T::TABLE), [id]).map(drop)
}

fn read_state(row: &Row) -> Result<State> {
    Ok(State {
        id: row.get("id")?,
        rev: row.get("rev")?,
        hash: row.get("hash")?,
        last_edited_by: row.get("last_edited_by")?,
        has_history: row.get("has_history")?,
    })
}

pub fn get_state<T: Stored>(db: &Connection, id: &str) -> Result<Option<State>> {
    db.prepare_cached("SELECT * FROM sync_state WHERE kind = ? AND id = ?")?
        .query_row([T::KIND, id], read_state)
        .optional()
}

pub fn put_state<T: Stored>(db: &Connection, state: &State) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO sync_state VALUES (?, ?, ?, ?, ?, ?)")?.execute(params![
        T::KIND, state.id, state.rev, state.hash, state.last_edited_by, state.has_history
    ])?;
    Ok(())
}

pub fn delete_state<T: Stored>(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM sync_state WHERE kind = ? AND id = ?", [T::KIND, id]).map(drop)
}

impl Store {
    /// Opens the diary file, or creates it. `key` is 64 hexadecimal digits.
    pub fn open(path: &Path, key: &str) -> Result<Self> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "key", format!("x'{key}'"))?;
        // Fails here if the key is wrong.
        db.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // Deleted text is overwritten, not just unlinked.
        db.pragma_update(None, "secure_delete", "ON")?;
        db.execute_batch(SCHEMA)?;
        Ok(Store { db: Mutex::new(db) })
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic elsewhere can't leave a half-made change, because every change is a transaction.
        self.db.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn write<T>(&self, work: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut db = self.db();
        let transaction = db.transaction()?;
        let result = work(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }

    pub fn all<T: Stored>(&self) -> Result<Vec<T>> {
        self.db().prepare_cached(&format!("SELECT * FROM {}", T::TABLE))?.query_map([], T::read)?.collect()
    }

    pub fn get<T: Stored>(&self, id: &str) -> Result<Option<T>> {
        get(&self.db(), id)
    }

    pub fn states<T: Stored>(&self) -> Result<HashMap<String, State>> {
        self.db()
            .prepare_cached("SELECT * FROM sync_state WHERE kind = ?")?
            .query_map([T::KIND], |row| read_state(row).map(|state| (state.id.clone(), state)))?
            .collect()
    }

    pub fn state<T: Stored>(&self, id: &str) -> Result<Option<State>> {
        get_state::<T>(&self.db(), id)
    }

    /// Saves typed text. `base` is the entry as the editor last knew it.
    ///
    /// If sync changed the text in the meantime, the typed text still wins, but the next push is marked as a
    /// conflict so that the server keeps the other text under earlier versions.
    pub fn save_text(&self, base: &Entry, title: &str, content: &str) -> Result<Entry> {
        self.write(|db| {
            let current = get::<Entry>(db, &base.id)?;
            if current.as_ref().is_some_and(|now| now.title != base.title || now.content != base.content) {
                db.execute("UPDATE sync_state SET rev = 0, hash = '' WHERE kind = 'entry' AND id = ?", [&base.id])?;
            }
            let mut entry = current.unwrap_or_else(|| base.clone());
            let old_text = entry.text();
            entry.title = title.into();
            entry.content = content.into();
            entry.tags = retag(&old_text, &entry.tags, &entry.text());
            entry.updated_at = now();
            entry.write(db)?;
            Ok(entry)
        })
    }

    /// Changes anything but the text. Does nothing if the entry is gone.
    pub fn change(&self, id: &str, edit: impl FnOnce(&mut Entry)) -> Result<Option<Entry>> {
        self.write(|db| {
            let Some(mut entry) = get::<Entry>(db, id)? else { return Ok(None) };
            edit(&mut entry);
            entry.updated_at = now();
            entry.write(db)?;
            Ok(Some(entry))
        })
    }

    pub fn save_notebook(&self, notebook: &Notebook) -> Result<()> {
        self.write(|db| notebook.write(db))
    }

    pub fn delete_entry(&self, id: &str) -> Result<()> {
        self.write(|db| delete::<Entry>(db, id))
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        self.db().query_row("SELECT value FROM settings WHERE name = ?", [name], |row| row.get(0)).optional()
    }

    pub fn set(&self, name: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.db().execute("INSERT OR REPLACE INTO settings VALUES (?, ?)", [name, value]),
            None => self.db().execute("DELETE FROM settings WHERE name = ?", [name]),
        }
        .map(drop)
    }
}

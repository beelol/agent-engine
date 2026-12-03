//! What Ollama measured for each loaded model, kept in SQLite, and the tags the app loaded itself.

use super::inventory::{Loaded, Model};
use anyhow::Result;
use std::collections::HashMap;

/// Measured sizes by (base tag, context), from Ollama's own numbers.
pub type Measured = HashMap<(String, u64), u64>;

pub fn ensure_tables(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_models_measured(tag TEXT NOT NULL, ctx INTEGER NOT NULL, bytes INTEGER NOT NULL, ollama_version TEXT, at INTEGER NOT NULL, PRIMARY KEY(tag, ctx));
         CREATE TABLE IF NOT EXISTS local_loads(tag TEXT PRIMARY KEY, at INTEGER NOT NULL);",
    )?;
    Ok(())
}

/// The tags the app loaded itself ([`note_loaded`]). Only these are ever unloaded to make room: a
/// model the user loaded in their own Ollama is left alone.
pub fn loaded_by_app(conn: &rusqlite::Connection) -> std::collections::HashSet<String> {
    let mut tags = std::collections::HashSet::new();

    let Ok(mut statement) = conn.prepare("SELECT tag FROM local_loads") else {
        return tags;
    };
    let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0)) else {
        return tags;
    };
    tags.extend(rows.flatten());

    tags
}

pub fn note_loaded(conn: &rusqlite::Connection, tag: &str, at: i64) {
    let _ = conn.execute("INSERT INTO local_loads(tag, at) VALUES(?1, ?2) ON CONFLICT(tag) DO UPDATE SET at=excluded.at", rusqlite::params![tag, at]);
}

pub fn note_unloaded(conn: &rusqlite::Connection, tag: &str) {
    let _ = conn.execute("DELETE FROM local_loads WHERE tag=?1", [tag]);
}

pub fn measured(conn: &rusqlite::Connection) -> Measured {
    let mut sizes = Measured::new();

    let Ok(mut statement) = conn.prepare("SELECT tag, ctx, bytes FROM local_models_measured")
    else {
        return sizes;
    };
    let read_row = |row: &rusqlite::Row| -> rusqlite::Result<(String, i64, i64)> {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    };
    let Ok(rows) = statement.query_map([], read_row) else {
        return sizes;
    };

    for (tag, context, bytes) in rows.flatten() {
        sizes.insert((tag, context as u64), bytes as u64);
    }

    sizes
}

/// Records what Ollama reports for every loaded model, under its base tag. Returns what was new.
pub fn record_measured(
    conn: &rusqlite::Connection,
    models: &[Model],
    loaded: &[Loaded],
    version: Option<&str>,
    now: i64,
) -> Result<Vec<(String, u64, u64)>> {
    const RECORDED: &str = "SELECT bytes FROM local_models_measured WHERE tag=?1 AND ctx=?2";
    const RECORD: &str = "INSERT INTO local_models_measured(tag, ctx, bytes, ollama_version, at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(tag, ctx) DO UPDATE SET bytes=excluded.bytes, ollama_version=excluded.ollama_version, at=excluded.at";

    let mut new = Vec::new();

    for copy in loaded {
        let Some(context) = copy.context else {
            continue;
        };
        if copy.size == 0 {
            continue;
        }

        let base = match models.iter().find(|model| model.tag == copy.tag) {
            Some(model) => model.base.clone(),
            None => copy.tag.clone(),
        };
        let size = copy.size as i64;

        let recorded: Option<i64> = conn
            .query_row(RECORDED, rusqlite::params![base, context as i64], |row| {
                row.get(0)
            })
            .ok();
        if recorded == Some(size) {
            continue;
        }

        conn.execute(
            RECORD,
            rusqlite::params![base, context as i64, size, version, now],
        )?;
        new.push((base, context, copy.size));
    }

    Ok(new)
}

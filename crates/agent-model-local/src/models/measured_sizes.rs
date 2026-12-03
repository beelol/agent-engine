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
    let mut out = std::collections::HashSet::new();
    if let Ok(mut stmt) = conn.prepare("SELECT tag FROM local_loads") {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            out.extend(rows.flatten());
        }
    }
    out
}

pub fn note_loaded(conn: &rusqlite::Connection, tag: &str, at: i64) {
    let _ = conn.execute("INSERT INTO local_loads(tag, at) VALUES(?1, ?2) ON CONFLICT(tag) DO UPDATE SET at=excluded.at", rusqlite::params![tag, at]);
}

pub fn note_unloaded(conn: &rusqlite::Connection, tag: &str) {
    let _ = conn.execute("DELETE FROM local_loads WHERE tag=?1", [tag]);
}

pub fn measured(conn: &rusqlite::Connection) -> Measured {
    let mut out = Measured::new();
    if let Ok(mut stmt) = conn.prepare("SELECT tag, ctx, bytes FROM local_models_measured") {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        }) {
            for (tag, ctx, bytes) in rows.flatten() {
                out.insert((tag, ctx as u64), bytes as u64);
            }
        }
    }
    out
}

/// Records what Ollama reports for every loaded model, under its base tag. Returns what was new.
pub fn record_measured(
    conn: &rusqlite::Connection,
    models: &[Model],
    loaded: &[Loaded],
    version: Option<&str>,
    now: i64,
) -> Result<Vec<(String, u64, u64)>> {
    let mut new = Vec::new();
    for l in loaded {
        let (Some(ctx), true) = (l.context, l.size > 0) else {
            continue;
        };
        let base = models
            .iter()
            .find(|m| m.tag == l.tag)
            .map(|m| m.base.clone())
            .unwrap_or_else(|| l.tag.clone());
        let before: Option<i64> = conn
            .query_row(
                "SELECT bytes FROM local_models_measured WHERE tag=?1 AND ctx=?2",
                rusqlite::params![base, ctx as i64],
                |r| r.get(0),
            )
            .ok();
        if before != Some(l.size as i64) {
            conn.execute("INSERT INTO local_models_measured(tag, ctx, bytes, ollama_version, at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(tag, ctx) DO UPDATE SET bytes=excluded.bytes, ollama_version=excluded.ollama_version, at=excluded.at", rusqlite::params![base, ctx as i64, l.size as i64, version, now])?;
            new.push((base, ctx, l.size));
        }
    }
    Ok(new)
}

//! Durable model selection by role. Stores model IDs only, never prompts or credentials.

use agent_model_core::{ModelId, ModelRole};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::time::Duration;

pub struct ModelStore {
    conn: Connection,
}

impl ModelStore {
    pub fn open(path: impl AsRef<Path>) -> rusqlite::Result<Self> {
        Self::from_connection(Connection::open(path)?)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> rusqlite::Result<Self> {
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS model_selection (
                role TEXT PRIMARY KEY NOT NULL CHECK (role IN ('conversation','research')),
                model_id TEXT NOT NULL CHECK (length(model_id) BETWEEN 1 AND 200)
            );",
        )?;
        Ok(Self { conn })
    }

    pub fn get(&self, role: ModelRole) -> rusqlite::Result<Option<ModelId>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT model_id FROM model_selection WHERE role = ?1",
                [role.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        raw.map(|id| ModelId::new(id).map_err(|_| rusqlite::Error::InvalidQuery))
            .transpose()
    }

    pub fn set(&self, role: ModelRole, model: &ModelId) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO model_selection(role, model_id) VALUES (?1, ?2)
             ON CONFLICT(role) DO UPDATE SET model_id = excluded.model_id",
            params![role.as_str(), model.as_str()],
        )?;
        Ok(())
    }

    pub fn clear(&self, role: ModelRole) -> rusqlite::Result<()> {
        self.conn.execute(
            "DELETE FROM model_selection WHERE role = ?1",
            [role.as_str()],
        )?;
        Ok(())
    }

    pub fn selections(&self) -> rusqlite::Result<Vec<(ModelRole, ModelId)>> {
        let mut out = Vec::new();
        for role in ModelRole::ALL {
            if let Some(model) = self.get(role)? {
                out.push((role, model));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections_are_independent_and_updateable() {
        let store = ModelStore::open_in_memory().unwrap();
        assert_eq!(store.get(ModelRole::Conversation).unwrap(), None);
        let chat = ModelId::new("qwen3.6:27b").unwrap();
        let research = ModelId::new("qwen3.5:9b-mlx").unwrap();
        store.set(ModelRole::Conversation, &chat).unwrap();
        store.set(ModelRole::Research, &research).unwrap();
        assert_eq!(store.get(ModelRole::Conversation).unwrap(), Some(chat));
        assert_eq!(store.get(ModelRole::Research).unwrap(), Some(research));
        store.clear(ModelRole::Conversation).unwrap();
        assert_eq!(store.selections().unwrap().len(), 1);
    }

    #[test]
    fn selection_survives_reopening_file() {
        let path = std::env::temp_dir().join(format!(
            "agent-model-sqlite-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let id = ModelId::new("local-chat").unwrap();
        ModelStore::open(&path)
            .unwrap()
            .set(ModelRole::Conversation, &id)
            .unwrap();
        let reopened = ModelStore::open(&path).unwrap();
        assert_eq!(reopened.get(ModelRole::Conversation).unwrap(), Some(id));
        drop(reopened);
        std::fs::remove_file(path).unwrap();
    }
}

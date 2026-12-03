//! Paired devices and the per-device request ledger in SQLite. Rows are isolated by the full
//! host id. No private key or pairing secret enters the database.

use crate::HostId;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use std::{fs::OpenOptions, os::unix::fs::OpenOptionsExt, path::Path};

pub struct DeviceStore {
    conn: Connection,
    host_id: HostId,
    run_id: Option<String>,
}

/// The outcome of claiming a (device, request id) pair for exactly-once execution.
#[derive(Debug, Clone, PartialEq)]
pub enum Claim {
    /// First time seen: run the request, then `finish_request`.
    New,
    /// Already completed: return this recorded outcome without running again.
    Recorded(serde_json::Value),
    /// Started but not finished. `same_run` is true when this host run owns it (still pending);
    /// false when an earlier run was interrupted (indeterminate).
    Unfinished { same_run: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRecord {
    pub client_id: String,
    pub name: String,
    pub last_counter: i64,
    pub revoked: bool,
}

impl DeviceStore {
    pub fn open(path: &Path, host_id: &HostId) -> Result<Self> {
        crate::identity::secure_directory(
            path.parent()
                .ok_or_else(|| anyhow::anyhow!("missing parent"))?,
        )?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(path)?;
        crate::identity::validate_private_file(&file)?;
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS gateway_devices(host_id TEXT NOT NULL, public_key BLOB NOT NULL, name TEXT NOT NULL, last_counter INTEGER NOT NULL, revoked INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(host_id,public_key));")?;
        conn.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS remote_requests(host_id TEXT NOT NULL, device_id TEXT NOT NULL, request_id TEXT NOT NULL, request_hash TEXT NOT NULL, outcome TEXT, PRIMARY KEY(host_id,device_id,request_id));")?;
        let has_owner: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('remote_requests') WHERE name='run_id')",
            [],
            |row| row.get(0),
        )?;
        if !has_owner {
            conn.execute_batch("ALTER TABLE remote_requests ADD COLUMN run_id TEXT;")?;
        }

        Ok(Self {
            conn,
            host_id: host_id.clone(),
            run_id: None,
        })
    }

    pub fn host_id(&self) -> &HostId {
        &self.host_id
    }

    /// Marks a new host run. Requests left unfinished by an earlier run become indeterminate.
    pub fn begin_run(&mut self) -> Result<()> {
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce)
            .map_err(|error| anyhow::anyhow!("link run identity: {error}"))?;
        self.conn.execute(
            "UPDATE remote_requests SET run_id=NULL WHERE host_id=?1 AND outcome IS NULL",
            [self.host_id.as_str()],
        )?;
        self.run_id = Some(crate::noise::hex(&nonce));

        Ok(())
    }

    pub(crate) fn register(&self, key: &[u8; 32], name: &str, counter: i64) -> Result<()> {
        ensure!(
            counter > 0 && !name.is_empty() && name.len() <= 256,
            "invalid device"
        );
        self.conn.execute("INSERT INTO gateway_devices(host_id, public_key, name, last_counter) VALUES(?1,?2,?3,?4)", params![self.host_id.as_str(), key.as_slice(), name, counter])?;

        Ok(())
    }

    pub(crate) fn accept_counter(&self, key: &[u8; 32], counter: i64) -> Result<()> {
        ensure!(counter > 0, "invalid counter");
        let changed = self.conn.execute("UPDATE gateway_devices SET last_counter=?3 WHERE host_id=?1 AND public_key=?2 AND revoked=0 AND last_counter<?3", params![self.host_id.as_str(), key.as_slice(), counter])?;
        ensure!(changed == 1, "unknown, revoked or replayed device");

        Ok(())
    }

    pub fn is_active(&self, key: &[u8; 32]) -> Result<bool> {
        Ok(self.conn.query_row("SELECT EXISTS(SELECT 1 FROM gateway_devices WHERE host_id=?1 AND public_key=?2 AND revoked=0)", params![self.host_id.as_str(), key.as_slice()], |row| row.get(0))?)
    }

    pub fn revoke(&self, key: &[u8; 32]) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE gateway_devices SET revoked=1 WHERE host_id=?1 AND public_key=?2 AND revoked=0",
            params![self.host_id.as_str(), key.as_slice()],
        )? == 1)
    }

    /// Revokes by the device identity the host shows its owner (SHA-256 of the public key).
    pub fn revoke_client(&self, client_id: &str) -> Result<bool> {
        for (key, id) in self.keys()? {
            if id == client_id {
                return self.revoke(&key);
            }
        }

        Ok(false)
    }

    pub fn devices(&self) -> Result<Vec<DeviceRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT public_key,name,last_counter,revoked FROM gateway_devices WHERE host_id=?1 ORDER BY rowid",
        )?;
        let rows = stmt.query_map([self.host_id.as_str()], |row| {
            let key: Vec<u8> = row.get(0)?;
            Ok(DeviceRecord {
                client_id: client_id_of(&key),
                name: row.get(1)?,
                last_counter: row.get(2)?,
                revoked: row.get::<_, i64>(3)? != 0,
            })
        })?;

        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn keys(&self) -> Result<Vec<([u8; 32], String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT public_key FROM gateway_devices WHERE host_id=?1")?;
        let keys = stmt.query_map([self.host_id.as_str()], |row| row.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for key in keys {
            let key = key?;
            let id = client_id_of(&key);
            if let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) {
                out.push((key, id));
            }
        }

        Ok(out)
    }

    pub fn active_device(&self, client_id: &str) -> Result<bool> {
        let mut stmt = self
            .conn
            .prepare("SELECT public_key FROM gateway_devices WHERE host_id=?1 AND revoked=0")?;
        let keys = stmt.query_map([self.host_id.as_str()], |row| row.get::<_, Vec<u8>>(0))?;
        for key in keys {
            if client_id_of(&key?) == client_id {
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// Claims a request id for a device. The same id with a different request hash is refused.
    pub fn claim(&self, device: &str, request: &str, hash: &str) -> Result<Claim> {
        let run_id = self
            .run_id
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("link run not started"))?;
        let changed = self.conn.execute("INSERT OR IGNORE INTO remote_requests(host_id,device_id,request_id,request_hash,run_id) VALUES(?1,?2,?3,?4,?5)", params![self.host_id.as_str(), device, request, hash, run_id])?;
        if changed == 1 {
            return Ok(Claim::New);
        }

        let (stored_hash, outcome, owner): (String, Option<String>, Option<String>) = self.conn.query_row("SELECT request_hash,outcome,run_id FROM remote_requests WHERE host_id=?1 AND device_id=?2 AND request_id=?3", params![self.host_id.as_str(), device, request], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?;
        ensure!(
            stored_hash == hash,
            "request ID reused for different intent"
        );

        match outcome {
            Some(outcome) => Ok(Claim::Recorded(serde_json::from_str(&outcome)?)),
            None => Ok(Claim::Unfinished {
                same_run: owner.as_ref() == Some(run_id),
            }),
        }
    }

    pub fn finish_request(
        &self,
        device: &str,
        request: &str,
        outcome: &serde_json::Value,
    ) -> Result<()> {
        let changed = self.conn.execute("UPDATE remote_requests SET outcome=?4 WHERE host_id=?1 AND device_id=?2 AND request_id=?3 AND outcome IS NULL AND run_id=?5", params![self.host_id.as_str(), device, request, serde_json::to_string(outcome)?, self.run_id])?;
        ensure!(changed == 1, "request belongs to an interrupted link run");

        Ok(())
    }
}

fn client_id_of(public_key: &[u8]) -> String {
    crate::noise::fingerprint(public_key)
}

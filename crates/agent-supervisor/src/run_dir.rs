//! The files of a run directory the app and the supervisor exchange (`launch.json`, `shim.json`,
//! `exit.json`), and how the supervisor creates every file there: for its owner only.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LaunchFile {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    /// Text written to stdin immediately after spawn (for stream-json harnesses).
    #[serde(default)]
    pub initial_stdin: Option<String>,
    /// Close stdin after the initial write (one-shot CLIs).
    #[serde(default)]
    pub close_stdin: bool,
    pub control_socket: String,
    /// Absolute deadline (milliseconds since the epoch) for the child. The supervisor enforces it
    /// even when the app that started it is unavailable: it writes [`crate::Hooks::deadline`]'s marker
    /// file, then sends SIGINT, SIGTERM and SIGKILL to the child's process group, 10 and 5 seconds
    /// apart, until the child ends.
    #[serde(default)]
    pub auto_execution_deadline_ms: Option<u64>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ShimInfo {
    pub shim_pid: u32,
    pub child_pid: u32,
    pub started_ms: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub spawn_error: Option<String>,
    pub ended_ms: u64,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Opens `path` for appending, created readable by its owner only: what the child printed, what it
/// was sent and how it ended can hold prompts, paths and secrets.
pub(crate) fn private_append(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}

/// Writes `bytes` to `path`, created readable by its owner only.
pub(crate) fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) {
    let tmp = path.with_extension("tmp");
    if let Ok(text) = serde_json::to_vec(value) {
        if private_write(&tmp, &text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

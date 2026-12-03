//! The output segments: append-only files of one JSON record per line, cut at a size.

use crate::hooks::{Hooks, Line};
use crate::run_dir::{now_ms, private_append};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const SEGMENT_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_LINE_BYTES: usize = 256 * 1024;

pub fn segment_path(dir: &Path, n: u64) -> PathBuf {
    dir.join(format!("output-{n:06}.log"))
}

pub(crate) struct SegmentWriter {
    pub(crate) dir: PathBuf,
    pub(crate) n: u64,
    file: std::fs::File,
    pub(crate) len: u64,
}

impl SegmentWriter {
    pub(crate) fn open(dir: &Path) -> std::io::Result<Self> {
        let mut n = 0;
        while segment_path(dir, n + 1).exists() {
            n += 1;
        }

        let file = private_append(&segment_path(dir, n))?;
        let len = file.metadata()?.len();

        Ok(Self {
            dir: dir.to_path_buf(),
            n,
            file,
            len,
        })
    }

    pub(crate) fn record(&mut self, stream: &str, data: &[u8]) {
        let mut truncated = false;
        let slice = if data.len() > MAX_LINE_BYTES {
            truncated = true;
            &data[..MAX_LINE_BYTES]
        } else {
            data
        };
        let text = String::from_utf8_lossy(slice);
        let text = text.trim_end_matches(['\n', '\r']);
        let mut rec = serde_json::json!({"t": now_ms(), "s": stream, "d": text});
        if truncated {
            rec["trunc"] = serde_json::Value::Bool(true);
        }

        let mut line = rec.to_string();
        line.push('\n');
        if self.len + line.len() as u64 > SEGMENT_BYTES && self.len > 0 {
            if let Ok(file) = private_append(&segment_path(&self.dir, self.n + 1)) {
                self.n += 1;
                self.file = file;
                self.len = 0;
            }
        }

        if self.file.write_all(line.as_bytes()).is_ok() {
            self.len += line.len() as u64;
            let _ = self.file.flush();
        }
    }
}

/// Records what was written to the child's stdin as [`Hooks::input`] decides.
pub(crate) fn record_input<H: Hooks>(out: &Mutex<SegmentWriter>, hooks: &H, data: &[u8]) {
    match hooks.input(data) {
        Line::Record => out.lock().unwrap().record("i", data),
        Line::Replace(bytes) => out.lock().unwrap().record("i", &bytes),

        Line::Drop => {}
    }
}

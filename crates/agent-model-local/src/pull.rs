//! Model downloads from the Ollama registry: the name asked for (with a mirror), the progress
//! summed over layers, and following `/api/pull` to its end.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The name asked of Ollama: the tag itself, or the tag at a mirror (`registry`, empty for none).
pub fn registry_name(tag: &str, registry: &str) -> String {
    let host = registry
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if host.is_empty() {
        return tag.to_string();
    }
    if tag.contains('/') {
        format!("{host}/{tag}")
    } else {
        format!("{host}/library/{tag}")
    }
}

/// Sums what Ollama reports per layer into one progress.
#[derive(Default)]
pub struct Progress {
    layers: BTreeMap<String, (u64, u64)>,
}

impl Progress {
    /// One line of `/api/pull`; returns the status text.
    pub fn line(&mut self, v: &Value) -> String {
        if let (Some(digest), Some(total)) = (v["digest"].as_str(), v["total"].as_u64()) {
            self.layers.insert(
                digest.to_string(),
                (v["completed"].as_u64().unwrap_or(0), total),
            );
        }
        v["status"].as_str().unwrap_or_default().to_string()
    }
    pub fn completed(&self) -> u64 {
        self.layers.values().map(|(c, _)| *c).sum()
    }
    pub fn total(&self) -> u64 {
        self.layers.values().map(|(_, t)| *t).sum()
    }
}

/// Follows `/api/pull` of `name` at `url` (an address [`crate::models::check_url`] accepted) to
/// its end. `each` is told every line's status and the progress so far, and stops the pull with
/// its error. `Ok(false)` when `cancel` was set: dropping the connection stops the pull, and Ollama
/// keeps the layers it already has, so asking again picks up where it stopped.
pub fn pull(
    url: &str,
    name: &str,
    cancel: &AtomicBool,
    mut each: impl FnMut(&str, &Progress) -> Result<()>,
) -> Result<bool> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(120))
        .build();
    let res = match agent
        .post(&format!("{url}/api/pull"))
        .set("content-type", "application/json")
        .send_string(&json!({"model": name, "stream": true}).to_string())
    {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => bail!(
            "Ollama answered {code}: {}",
            r.into_string()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect::<String>()
        ),
        Err(e) => bail!("Ollama is not answering: {e}"),
    };
    let mut progress = Progress::default();
    let mut success = false;
    for line in BufReader::new(res.into_reader()).lines() {
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let line = line.map_err(|e| anyhow!("the download stopped: {e}"))?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(e) = v["error"].as_str() {
            bail!("Ollama could not download {name}: {e}");
        }
        let status = progress.line(&v);
        if status == "success" {
            success = true;
        }
        each(&status, &progress)?;
    }
    if cancel.load(Ordering::SeqCst) {
        return Ok(false);
    }
    if !success {
        bail!("the download of {name} ended before Ollama reported success");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_summed_over_layers() {
        let mut p = Progress::default();
        assert_eq!(
            p.line(&json!({"status": "pulling manifest"})),
            "pulling manifest"
        );
        assert_eq!((p.completed(), p.total()), (0, 0));
        p.line(&json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 250}));
        p.line(&json!({"status": "pulling bbb", "digest": "sha256:bbb", "total": 200}));
        assert_eq!((p.completed(), p.total()), (250, 1200));
        p.line(&json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 1000}));
        p.line(&json!({"status": "pulling bbb", "digest": "sha256:bbb", "total": 200, "completed": 200}));
        assert_eq!((p.completed(), p.total()), (1200, 1200));
        assert_eq!(p.line(&json!({"status": "success"})), "success");
    }

    #[test]
    fn a_mirror_changes_the_name_asked_for() {
        assert_eq!(registry_name("qwen2.5-coder:7b", ""), "qwen2.5-coder:7b");
        assert_eq!(
            registry_name("qwen2.5-coder:7b", "https://mirror.example.invalid/"),
            "mirror.example.invalid/library/qwen2.5-coder:7b"
        );
        assert_eq!(
            registry_name("someone/model:1b", "https://mirror.example.invalid"),
            "mirror.example.invalid/someone/model:1b"
        );
    }
}

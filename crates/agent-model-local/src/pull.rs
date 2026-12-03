//! Model downloads from the Ollama registry: the name asked for (with a mirror), the progress
//! summed over layers, and following `/api/pull` to its end.

use crate::models::ollama_api::answered;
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
    pub fn line(&mut self, line: &Value) -> String {
        if let (Some(digest), Some(total)) = (line["digest"].as_str(), line["total"].as_u64()) {
            let completed = line["completed"].as_u64().unwrap_or(0);
            self.layers.insert(digest.to_string(), (completed, total));
        }

        line["status"].as_str().unwrap_or_default().to_string()
    }

    pub fn completed(&self) -> u64 {
        self.layers.values().map(|(completed, _)| *completed).sum()
    }

    pub fn total(&self) -> u64 {
        self.layers.values().map(|(_, total)| *total).sum()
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
    let request = json!({"model": name, "stream": true}).to_string();
    let response = answered(
        agent
            .post(&format!("{url}/api/pull"))
            .set("content-type", "application/json")
            .send_string(&request),
    )?;

    let mut progress = Progress::default();
    let mut success = false;

    for line in BufReader::new(response.into_reader()).lines() {
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }

        let line = line.map_err(|error| anyhow!("the download stopped: {error}"))?;
        let Ok(update) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(error) = update["error"].as_str() {
            bail!("Ollama could not download {name}: {error}");
        }

        let status = progress.line(&update);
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

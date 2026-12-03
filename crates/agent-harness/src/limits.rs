//! Usage and rate limits per account, only as the harness reports them:
//! - Codex writes `token_count` events with `rate_limits` (5-hour and weekly windows) into the
//!   account's own session logs (`$CODEX_HOME/sessions/**/rollout-*.jsonl`); the newest one counts.
//! - Claude Code streams `rate_limit_event`s; [`claude_limits`] normalizes one.
//!
//! Anything else is "not reported"; nothing is estimated or invented.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn window_label(minutes: i64) -> String {
    match minutes {
        300 => "5 hours".into(),
        10080 => "week".into(),
        1440 => "day".into(),
        minutes if minutes % 1440 == 0 => format!("{} days", minutes / 1440),
        minutes if minutes % 60 == 0 => format!("{} hours", minutes / 60),

        minutes => format!("{minutes} min"),
    }
}

/// Newest rollout log under `sessions` (walks year/month/day directories newest first).
fn newest_rollout(codex_home: &Path) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut stack = vec![codex_home.join("sessions")];
    let mut visited = 0;
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            visited += 1;
            if visited > 20000 {
                break;
            }

            let p = e.path();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
            {
                let m = meta.modified().ok()?;
                if best.as_ref().is_none_or(|(t, _)| m > *t) {
                    best = Some((m, p));
                }
            }
        }
    }

    best.map(|(_, p)| p)
}

/// The last `rate_limits` a Codex session log recorded (reads only token_count lines).
pub fn codex_limits(codex_home: &Path) -> Option<Value> {
    let file = newest_rollout(codex_home)?;
    let text = std::fs::read_to_string(&file).ok()?;

    let newest = text
        .lines()
        .rev()
        .find(|line| line.contains("\"token_count\"") && line.contains("\"rate_limits\""))?;
    let event: Value = serde_json::from_str(newest).ok()?;
    let limits = &event["payload"]["rate_limits"];

    let mut windows = Vec::new();
    for key in ["primary", "secondary"] {
        let window = &limits[key];
        let Some(used_percent) = window["used_percent"].as_f64() else {
            continue;
        };

        let minutes = window["window_minutes"].as_i64().unwrap_or(0);
        let resets_at_ms = window["resets_at"].as_i64().map(|seconds| seconds * 1000);
        windows.push(json!({
            "label": window_label(minutes),
            "used": used_percent / 100.0,
            "resets_at_ms": resets_at_ms,
        }));
    }

    Some(json!({
        "reported": true,
        "source": "Codex session log",
        "plan": limits["plan_type"],
        "windows": windows,
        "observed_ms": modified_ms(&file),
        "limited": limits["rate_limit_reached_type"].is_string(),
    }))
}

/// When `file` was last written, in milliseconds since 1970.
fn modified_ms(file: &Path) -> Option<i64> {
    let modified = std::fs::metadata(file).ok()?.modified().ok()?;
    let since_1970 = modified.duration_since(std::time::UNIX_EPOCH).ok()?;

    Some(since_1970.as_millis() as i64)
}

/// Normalizes a Claude `rate_limit_info` (as recorded by the adapter).
pub fn claude_limits(info: &Value, observed_ms: i64) -> Value {
    let mut windows = Vec::new();

    if let Some(reported) = info["unifiedWindows"].as_object() {
        for (key, window) in reported {
            let Some(used) = window["utilization"].as_f64() else {
                continue;
            };

            let label = match key.as_str() {
                "five_hour" => "5 hours".to_string(),
                "seven_day" => "week".to_string(),
                "seven_day_opus" => "week (Opus)".to_string(),
                other => other.replace('_', " "),
            };
            let resets_at_ms = window["resetsAt"].as_i64().map(|seconds| seconds * 1000);
            windows.push(json!({
                "label": label,
                "used": used,
                "resets_at_ms": resets_at_ms,
            }));
        }
    }

    let status = &info["status"];
    let limited = status.is_string() && *status != "allowed";

    json!({
        "reported": true,
        "source": "Claude rate_limit_event",
        "windows": windows,
        "observed_ms": observed_ms,
        "status": status,
        "limited": limited,
    })
}

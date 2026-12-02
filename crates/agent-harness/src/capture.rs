//! A real usage-limit reply, scrubbed so it can be kept as a fixture.
//!
//! A real limit cannot be reached cheaply, so an app's fixtures of a harness's limit reply are
//! often shapes read from the harness's source. When a turn in normal use ends on a usage limit, an
//! app can keep what the harness printed in that turn, scrubbed here (emails, tokens, ids, UUIDs,
//! timestamps, paths and ray ids replaced; reset times kept as offsets), and check its fixtures
//! against it later. [`save_in`] keeps the last few only.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// How many saved replies are kept; older ones are removed.
pub const KEEP: usize = 20;
/// The most of a turn's output that is saved.
pub const MAX_BYTES: usize = 256 * 1024;

/// Claude Code's init lists what this machine has installed; only the harness's own facts stay.
const INIT_KEEP: [&str; 11] = [
    "type",
    "subtype",
    "cwd",
    "session_id",
    "tools",
    "model",
    "permissionMode",
    "apiKeySource",
    "claude_code_version",
    "output_style",
    "uuid",
];

fn re(cell: &'static OnceLock<regex::Regex>, pattern: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pattern).unwrap())
}

/// Personal data in one string replaced: emails (with `name`), ray and request ids, temporary and
/// home paths (macOS and Linux), UUIDs.
pub fn scrub_text(s: &str, name: &str) -> String {
    static EMAIL: OnceLock<regex::Regex> = OnceLock::new();
    static RAY: OnceLock<regex::Regex> = OnceLock::new();
    static REQ: OnceLock<regex::Regex> = OnceLock::new();
    static PATH: OnceLock<regex::Regex> = OnceLock::new();
    static UUID: OnceLock<regex::Regex> = OnceLock::new();
    let s = re(&EMAIL, r"[\w.+-]+@[\w-]+(\.[\w-]+)+")
        .replace_all(s, format!("{name}@example.invalid").as_str())
        .into_owned();
    let s = re(&RAY, r"(cf-ray: )[0-9a-f]+(-\w+)?")
        .replace_all(&s, "${1}redacted")
        .into_owned();
    let s = re(&REQ, r"\b(req|msg|toolu|request)_[A-Za-z0-9]+")
        .replace_all(&s, "${1}_redacted")
        .into_owned();
    let s = re(
        &PATH,
        r#"(/private/tmp|/tmp|/Users|/home/|/var/folders)[^"\s,)]*"#,
    )
    .replace_all(&s, "{{CWD}}")
    .into_owned();
    re(
        &UUID,
        r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}",
    )
    .replace_all(&s, "00000000-0000-4000-8000-000000000000")
    .into_owned()
}

/// One harness line scrubbed, with `now_s` the time it was printed: session ids, working
/// directories, timestamps and ids replaced, reset times kept as offsets from `now_s`, and of
/// Claude Code's init only the harness's own facts.
pub fn scrub(v: &Value, name: &str, now_s: i64) -> Value {
    match v {
        Value::Object(o) => {
            let init = o.get("type").and_then(Value::as_str) == Some("system")
                && o.get("subtype").and_then(Value::as_str) == Some("init");
            let mut out = Map::new();
            for (k, x) in o {
                if init && !INIT_KEEP.contains(&k.as_str()) {
                    continue;
                }
                let y = match k.as_str() {
                    "session_id" | "thread_id" | "threadId" => Value::String("{{SESSION}}".into()),
                    "cwd" | "original_cwd" => Value::String("{{CWD}}".into()),
                    "timestamp" => Value::String("2026-01-01T00:00:00.000Z".into()),
                    "resetsAt" if x.is_number() => Value::String(format!(
                        "{{{{RESET:+{}}}}}",
                        x.as_f64().unwrap_or(0.0) as i64 - now_s
                    )),
                    "uuid" | "request_id" | "id" if x.is_string() => {
                        let t = x.as_str().unwrap_or_default();
                        Value::String(if t.starts_with("item_") {
                            scrub_text(t, name)
                        } else {
                            format!("redacted-{k}")
                        })
                    }
                    _ => scrub(x, name, now_s),
                };
                out.insert(k.clone(), y);
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| scrub(x, name, now_s)).collect()),
        Value::String(s) => Value::String(scrub_text(s, name)),
        other => other.clone(),
    }
}

/// The lines of the turn that ended last, scrubbed: from the last turn start a harness prints
/// (Claude Code's init, Codex's `thread.started` or `turn/started`). `lines` are the run's raw
/// output records (`{"t": ms, "s": "o"|"e"|"i", "d": text}`); only what the harness printed on
/// stdout is kept, never the app's own lines or the harness's stderr.
pub fn last_turn(lines: &[Value]) -> Vec<String> {
    let mut out: Vec<(i64, Value)> = Vec::new();
    for l in lines {
        let Some(d) = l["d"].as_str() else { continue };
        if l["s"].as_str() != Some("o") || d.starts_with('[') {
            continue;
        }
        for one in d.lines() {
            if let Ok(j) = serde_json::from_str::<Value>(one) {
                let starts = (j["type"] == "system" && j["subtype"] == "init")
                    || j["type"] == "thread.started"
                    || j["method"] == "turn/started";
                if starts {
                    out.clear();
                }
                out.push((l["t"].as_i64().unwrap_or(0), j));
            }
        }
    }
    out.into_iter()
        .map(|(t, j)| {
            serde_json::to_string(&scrub(&j, "account", t.div_euclid(1000))).unwrap_or_default()
        })
        .collect()
}

/// Saves a usage-limit turn's scrubbed lines under `dir` (`<harness>-<ms>.jsonl`), keeping the
/// last `KEEP`. Returns the file written.
pub fn save_in(
    dir: &Path,
    harness: &str,
    lines: &[String],
    now_ms: i64,
) -> std::io::Result<Option<PathBuf>> {
    if lines.is_empty() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let mut text = String::new();
    for l in lines {
        if text.len() + l.len() + 1 > MAX_BYTES {
            break;
        }
        text.push_str(l);
        text.push('\n');
    }
    let safe: String = harness
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let file = dir.join(format!("{safe}-{now_ms}.jsonl"));
    std::fs::write(&file, text)?;
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    all.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
    while all.len() > KEEP {
        let _ = std::fs::remove_file(all.remove(0));
    }
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scrubbing_follows_record_py() {
        let now = 1_800_000_000;
        let init = json!({"type": "system", "subtype": "init", "cwd": "/Users/someone/repo", "session_id": "0f3c2b1a-1111-4222-8333-444455556666",
            "tools": ["Bash"], "model": "claude-haiku-5-5", "mcp_servers": [{"name": "private"}], "plugins": ["mine"], "claude_code_version": "2.1.311", "uuid": "0f3c2b1a-1111-4222-8333-444455556666"});
        assert_eq!(
            scrub(&init, "account", now),
            json!({"type": "system", "subtype": "init", "cwd": "{{CWD}}", "session_id": "{{SESSION}}",
            "tools": ["Bash"], "model": "claude-haiku-5-5", "claude_code_version": "2.1.311", "uuid": "redacted-uuid"}),
            "the machine's installed list is dropped"
        );
        let event = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": now + 12_488, "rateLimitType": "five_hour"},
            "uuid": "u-1", "session_id": "s-1"});
        assert_eq!(
            scrub(&event, "account", now)["rate_limit_info"]["resetsAt"],
            "{{RESET:+12488}}",
            "a reset is kept as an offset"
        );
        let words = json!({"type": "error", "message": "401 for owner.name+x@corp.example.com at /Users/owner/work/x.rs, cf-ray: 8f2a9c-SJC, request id: req_AbC123, msg_9z, toolu_01X, 0f3c2b1a-1111-4222-8333-444455556666",
            "item": {"id": "item_3"}, "request_id": "r-9", "timestamp": "2026-11-26T12:00:00Z", "thread_id": "t"});
        assert_eq!(
            scrub(&words, "account", now),
            json!({"type": "error",
            "message": "401 for account@example.invalid at {{CWD}}, cf-ray: redacted, request id: req_redacted, msg_redacted, toolu_redacted, 00000000-0000-4000-8000-000000000000",
            "item": {"id": "item_3"}, "request_id": "redacted-request_id", "timestamp": "2026-01-01T00:00:00.000Z", "thread_id": "{{SESSION}}"})
        );
        assert_eq!(
            scrub_text(
                "failed in /home/someone/work/x.rs, see /tmp/run-1",
                "account"
            ),
            "failed in {{CWD}}, see {{CWD}}",
            "a Linux home path is replaced like a macOS one"
        );
    }

    #[test]
    fn the_last_turn_is_kept_and_nothing_of_overseers() {
        let raw = vec![
            json!({"t": 1_000, "s": "o", "d": "{\"type\":\"thread.started\",\"thread_id\":\"old\"}"}),
            json!({"t": 1_100, "s": "o", "d": "{\"type\":\"turn.completed\"}"}),
            json!({"t": 2_000, "s": "i", "d": "{\"prompt\":\"private prompt\"}"}),
            json!({"t": 2_000, "s": "o", "d": "[private native protocol frame]"}),
            json!({"t": 2_000, "s": "e", "d": "stderr owner@corp.example.com"}),
            json!({"t": 2_000, "s": "o", "d": "{\"type\":\"thread.started\",\"thread_id\":\"new\"}\n{\"type\":\"turn.started\"}"}),
            json!({"t": 2_100, "s": "o", "d": "{\"type\":\"error\",\"message\":\"You\u{2019}ve hit your usage limit. Try again later.\"}"}),
            json!({"t": 2_100, "s": "o", "d": "not json"}),
        ];
        assert_eq!(last_turn(&raw), vec![
            r#"{"thread_id":"{{SESSION}}","type":"thread.started"}"#.to_string(),
            r#"{"type":"turn.started"}"#.to_string(),
            "{\"message\":\"You\u{2019}ve hit your usage limit. Try again later.\",\"type\":\"error\"}".to_string(),
        ]);
    }

    #[test]
    fn saved_replies_are_bounded() {
        let dir = std::env::temp_dir().join(format!("limit-capture-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for n in 0..(KEEP as i64 + 3) {
            save_in(&dir, "claude", &["{}".to_string()], 1_000 + n).unwrap();
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), KEEP);
        assert!(
            save_in(&dir, "codex", &[], 1).unwrap().is_none(),
            "nothing to save, nothing written"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

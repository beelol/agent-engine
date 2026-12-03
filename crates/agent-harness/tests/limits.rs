use agent_harness::limits::{claude_limits, codex_limits};
use serde_json::json;

#[test]
fn codex_session_log_limits_are_read_from_the_newest_token_count() {
    let dir = std::env::temp_dir().join(format!("ovs-usage-{}", std::process::id()));
    let day = dir.join("sessions/2026/09/25");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("rollout-a.jsonl"), concat!(
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"agent_message\",\"message\":\"secret words\"}}\n",
        "{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\",\"rate_limits\":{\"primary\":{\"used_percent\":12.0,\"window_minutes\":300,\"resets_at\":1790413619},\"secondary\":{\"used_percent\":61.5,\"window_minutes\":10080,\"resets_at\":1790972190},\"plan_type\":\"team\"}}}\n",
    )).unwrap();
    let u = codex_limits(&dir).unwrap();
    assert_eq!(u["plan"], "team");
    assert_eq!(u["windows"][0]["label"], "5 hours");
    assert!((u["windows"][0]["used"].as_f64().unwrap() - 0.12).abs() < 1e-9);
    assert_eq!(u["windows"][1]["label"], "week");
    assert_eq!(u["windows"][1]["resets_at_ms"], 1790972190000i64);
    assert!(!u.to_string().contains("secret"), "only limits are read");
    std::fs::remove_dir_all(&dir).ok();
}
#[test]
fn claude_rate_limit_info_is_normalized() {
    let info = json!({"status": "allowed", "unifiedWindows": {"five_hour": {"utilization": 0.1, "resetsAt": 1790429400}, "seven_day": {"utilization": 0.46, "resetsAt": 1790568000}}});
    let u = claude_limits(&info, 5);
    assert_eq!(u["windows"].as_array().unwrap().len(), 2);
    assert!(u["windows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["label"] == "week" && w["used"] == 0.46));
    assert_eq!(u["limited"], false);
}

/// A Codex home whose newest session log holds `lines`.
fn codex_home(name: &str, lines: &[&str]) -> std::path::PathBuf {
    let home = std::env::temp_dir().join(format!("limits-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let day = home.join("sessions/2026/01/01");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::write(day.join("notes.txt"), "not a session log").unwrap();
    std::fs::write(day.join("rollout-a.jsonl"), lines.join("\n")).unwrap();
    home
}

fn token_count(rate_limits: serde_json::Value) -> String {
    json!({"type": "event_msg", "payload": {"type": "token_count", "rate_limits": rate_limits}})
        .to_string()
}

#[test]
fn codex_windows_are_labelled_by_their_length() {
    let labels = [
        (1440, "day"),
        (2880, "2 days"),
        (120, "2 hours"),
        (45, "45 min"),
    ];
    for (minutes, label) in labels {
        let line =
            token_count(json!({"primary": {"used_percent": 50.0, "window_minutes": minutes}}));
        let home = codex_home("labels", &[&line]);
        let limits = codex_limits(&home).unwrap();
        assert_eq!(limits["windows"][0]["label"], label, "{minutes} minutes");
        std::fs::remove_dir_all(&home).unwrap();
    }
}

#[test]
fn codex_limits_keep_only_what_the_log_reports() {
    // The older line is passed over; the newest decides.
    let older = token_count(json!({"primary": {"used_percent": 1.0, "window_minutes": 300}}));
    let newest = token_count(json!({
        "primary": {"window_minutes": 300},
        "secondary": {"used_percent": 100.0},
        "rate_limit_reached_type": "secondary",
    }));
    let home = codex_home("reported", &[&older, &newest]);
    let limits = codex_limits(&home).unwrap();
    std::fs::remove_dir_all(&home).unwrap();

    assert_eq!(limits["reported"], true);
    assert_eq!(limits["source"], "Codex session log");
    assert_eq!(limits["plan"], serde_json::Value::Null);
    assert_eq!(limits["limited"], true);
    assert!(limits["observed_ms"].as_i64().unwrap() > 0);
    // A window without a used share is left out; one without a length or a reset says so.
    assert_eq!(
        limits["windows"],
        json!([{"label": "0 days", "used": 1.0, "resets_at_ms": null}])
    );
}

#[test]
fn codex_limits_are_not_reported_without_a_readable_limits_line() {
    let missing = std::env::temp_dir().join(format!("limits-none-{}", std::process::id()));
    assert!(codex_limits(&missing).is_none(), "no sessions folder");

    let chat_only = codex_home(
        "chat",
        &[r#"{"type":"event_msg","payload":{"type":"agent_message"}}"#],
    );
    assert!(codex_limits(&chat_only).is_none(), "no limits line");
    std::fs::remove_dir_all(&chat_only).unwrap();

    let broken = codex_home("broken", &[r#"{"token_count" "rate_limits" not json"#]);
    assert!(
        codex_limits(&broken).is_none(),
        "a limits line that is not JSON"
    );
    std::fs::remove_dir_all(&broken).unwrap();
}

#[test]
fn claude_windows_are_named_and_a_refused_status_is_a_limit() {
    let info = json!({"status": "rejected", "unifiedWindows": {
        "seven_day_opus": {"utilization": 1.0, "resetsAt": 1790568000},
        "one_hour_burst": {"utilization": 0.5},
        "five_hour": {"resetsAt": 1790429400},
    }});
    let limits = claude_limits(&info, 7);

    assert_eq!(limits["reported"], true);
    assert_eq!(limits["source"], "Claude rate_limit_event");
    assert_eq!(limits["observed_ms"], 7);
    assert_eq!(limits["status"], "rejected");
    assert_eq!(limits["limited"], true);
    let windows = limits["windows"].as_array().unwrap();
    assert_eq!(
        windows.len(),
        2,
        "a window without a used share is left out"
    );
    assert!(windows
        .contains(&json!({"label": "week (Opus)", "used": 1.0, "resets_at_ms": 1790568000000i64})));
    assert!(
        windows.contains(&json!({"label": "one hour burst", "used": 0.5, "resets_at_ms": null}))
    );

    let silent = claude_limits(&json!({}), 0);
    assert_eq!(
        silent,
        json!({"reported": true, "source": "Claude rate_limit_event", "windows": [], "observed_ms": 0, "status": null, "limited": false})
    );
}

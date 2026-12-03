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

use agent_harness::capture::{last_turn, save_in, scrub, scrub_text, KEEP};
use serde_json::json;

#[test]
fn personal_data_is_scrubbed() {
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
fn the_last_turn_is_kept_and_nothing_of_the_apps() {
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

use crate::common::shipped;
use agent_model_local::models::{catalogue, COMFORTABLE_CONTEXT};
use serde_json::json;

#[test]
fn shipped_qwen3_coder_has_the_pinned_mlx_qualification_candidate() {
    let qwen = shipped()
        .into_iter()
        .find(|entry| entry.tag == "qwen3-coder:30b")
        .expect("qwen3-coder:30b is in the shipped catalogue");
    let mlx = qwen
        .variants
        .into_iter()
        .find(|variant| variant.runtime == "mlx")
        .expect("qwen3-coder:30b has an MLX variant");

    assert_eq!(mlx.model, "qwen3-coder-30b-a3b-instruct-4bit");
    assert_eq!(
        mlx.source.as_deref(),
        Some("mlx-community/Qwen3-Coder-30B-A3B-Instruct-4bit")
    );
    assert_eq!(
        mlx.revision.as_deref(),
        Some("6e302ea604ad9ab206367e2c501d1571023e7b6d")
    );
    assert_eq!(mlx.disk_bytes, 17_197_120_751);
    assert_eq!(mlx.max_context, 262_144);
    assert_eq!(mlx.platforms, ["macos-arm64"]);
    assert_eq!(mlx.verified["opencode"]["status"], "passed");
    assert_eq!(mlx.verified["opencode"]["runtime"], "mlx-lm 0.32.2");
    assert_eq!(
        mlx.verified["opencode"]["evidence"],
        "MLX-LM run record for qwen3-coder-30b-a3b-instruct-4bit"
    );
}

#[test]
fn checks_recorded_on_this_machine_are_laid_over_the_shipped_catalogue() {
    let shipped = json!({"models": [
        {"tag": "a:1b", "disk_bytes": 10, "verified": {"opencode": {"status": "failed", "note": "edit did not apply"}, "codex": {"status": "passed"}}},
        {"tag": "plain:1b", "disk_bytes": 20},
        {"tag": "noteless:1b", "disk_bytes": 25, "verified": {"opencode": {"status": "failed"}}},
        {"disk_bytes": 30},
        {"tag": "sizeless:1b"},
    ]})
    .to_string();
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("local.json");
    let recorded = json!({"models": [
        {"tag": "a:1b", "disk_bytes": 999, "verified": {"opencode": {"status": "passed"}}},
        {"tag": "plain:1b", "disk_bytes": 20, "verified": {"opencode": {"status": "passed"}}},
        {"tag": "new:1b", "disk_bytes": 40, "tier": 2, "max_context": 8192},
    ]});

    // Alone, the shipped catalogue keeps every entry that has a tag and a size.
    let alone = catalogue(&shipped, &local);
    let tags: Vec<&str> = alone.iter().map(|entry| entry.tag.as_str()).collect();
    assert_eq!(tags, ["a:1b", "plain:1b", "noteless:1b"]);
    assert_eq!(
        (alone[1].tier, alone[1].max_context),
        (9, COMFORTABLE_CONTEXT)
    );
    assert!(!alone[0].verified_with("opencode") && alone[0].verified_with("codex"));
    assert_eq!(
        alone[0].verification_note("opencode"),
        "failed its check with opencode: edit did not apply"
    );
    assert_eq!(
        alone[1].verification_note("opencode"),
        "not verified with opencode"
    );
    assert_eq!(
        alone[2].verification_note("opencode"),
        "failed its check with opencode: no note"
    );

    // A local file that is not JSON changes nothing.
    std::fs::write(&local, "not json").unwrap();
    assert_eq!(catalogue(&shipped, &local).len(), 3);

    // Its checks win harness by harness, the shipped facts stay, and its new entries are added.
    std::fs::write(&local, recorded.to_string()).unwrap();
    let merged = catalogue(&shipped, &local);
    let tags: Vec<&str> = merged.iter().map(|entry| entry.tag.as_str()).collect();
    assert_eq!(tags, ["a:1b", "plain:1b", "noteless:1b", "new:1b"]);
    assert_eq!(merged[0].disk_bytes, 10);
    assert!(merged[0].verified_with("opencode") && merged[0].verified_with("codex"));
    assert!(
        !merged[1].verified_with("opencode"),
        "an entry shipped without checks takes none"
    );
    assert_eq!((merged[3].tier, merged[3].max_context), (2, 8192));

    assert!(
        catalogue("not json", &local).len() == 3 && catalogue("not json", dir.path()).is_empty()
    );
}

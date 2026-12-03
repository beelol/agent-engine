use agent_model_local::pull::{registry_name, Progress};
use serde_json::json;

#[test]
fn progress_is_summed_over_layers() {
    let mut p = Progress::default();
    assert_eq!(
        p.line(&json!({"status": "pulling manifest"})),
        "pulling manifest"
    );
    assert_eq!((p.completed(), p.total()), (0, 0));
    p.line(
        &json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 250}),
    );
    p.line(&json!({"status": "pulling bbb", "digest": "sha256:bbb", "total": 200}));
    assert_eq!((p.completed(), p.total()), (250, 1200));
    p.line(
        &json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 1000}),
    );
    p.line(
        &json!({"status": "pulling bbb", "digest": "sha256:bbb", "total": 200, "completed": 200}),
    );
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

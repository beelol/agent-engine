mod fake_ollama;

use agent_model_local::pull::{pull, registry_name, Progress};
use fake_ollama::{FakeOllama, Reply};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Ollama whose registry has `known:1b`, loses the connection on `cut:1b`, never finishes
/// `unfinished:1b` and refuses everything else.
fn registry() -> FakeOllama {
    FakeOllama::start(|request| match request.body["model"].as_str() {
        Some("known:1b") => Reply::lines(&[
            json!({"status": "pulling manifest"}),
            json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 250}),
            json!({"status": "pulling aaa", "digest": "sha256:aaa", "total": 1000, "completed": 1000}),
            json!({"status": "success"}),
        ]),
        Some("cut:1b") => Reply::lines(&[json!({"status": "pulling manifest"})]).cut_short(),
        Some("unfinished:1b") => Reply::text(200, "not json\n{\"status\": \"pulling manifest\"}\n"),
        Some("missing:1b") => Reply::lines(&[
            json!({"status": "pulling manifest"}),
            json!({"error": "pull model manifest: file does not exist"}),
        ]),
        _ => Reply::text(500, "boom"),
    })
}

#[test]
fn a_pull_is_followed_to_its_success() {
    let ollama = registry();
    let cancel = AtomicBool::new(false);
    let mut seen = Vec::new();

    let finished = pull(&ollama.url, "known:1b", &cancel, |status, progress| {
        seen.push((status.to_string(), progress.completed(), progress.total()));
        Ok(())
    })
    .unwrap();

    assert!(finished);
    assert_eq!(
        seen,
        [
            ("pulling manifest".to_string(), 0, 0),
            ("pulling aaa".to_string(), 250, 1000),
            ("pulling aaa".to_string(), 1000, 1000),
            ("success".to_string(), 1000, 1000),
        ]
    );
    let asked = ollama.requests();
    assert_eq!(
        (asked[0].method.as_str(), asked[0].path.as_str()),
        ("POST", "/api/pull")
    );
    assert_eq!(asked[0].body, json!({"model": "known:1b", "stream": true}));
}

#[test]
fn a_pull_that_fails_says_why() {
    let ollama = registry();
    let cancel = AtomicBool::new(false);
    let failure = |name: &str| {
        pull(&ollama.url, name, &cancel, |_, _| Ok(()))
            .unwrap_err()
            .to_string()
    };

    assert_eq!(
        failure("missing:1b"),
        "Ollama could not download missing:1b: pull model manifest: file does not exist"
    );
    assert_eq!(
        failure("unfinished:1b"),
        "the download of unfinished:1b ended before Ollama reported success"
    );
    assert_eq!(failure("refused:1b"), "Ollama answered 500: boom");
    assert!(
        failure("cut:1b").starts_with("the download stopped: "),
        "{}",
        failure("cut:1b")
    );

    let refused = pull(&ollama.url, "known:1b", &cancel, |status, _| {
        anyhow::ensure!(status != "pulling aaa", "the caller stopped it");
        Ok(())
    });
    assert_eq!(refused.unwrap_err().to_string(), "the caller stopped it");

    let nothing = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = format!("http://{}", nothing.local_addr().unwrap());
    drop(nothing);
    let unreachable = pull(&closed, "known:1b", &cancel, |_, _| Ok(())).unwrap_err();
    assert!(
        unreachable
            .to_string()
            .starts_with("Ollama is not answering: "),
        "{unreachable}"
    );
}

#[test]
fn a_cancelled_pull_stops_without_an_error() {
    let ollama = registry();

    // Cancelled before the first line is read.
    let cancelled = AtomicBool::new(true);
    let mut lines = 0;
    let finished = pull(&ollama.url, "known:1b", &cancelled, |_, _| {
        lines += 1;
        Ok(())
    });
    assert!(!finished.unwrap());
    assert_eq!(lines, 0);

    // Cancelled while the last line is handled.
    let cancel = AtomicBool::new(false);
    let finished = pull(&ollama.url, "known:1b", &cancel, |status, _| {
        if status == "success" {
            cancel.store(true, Ordering::SeqCst);
        }
        Ok(())
    });
    assert!(!finished.unwrap());
}

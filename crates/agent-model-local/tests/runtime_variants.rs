mod common;

use agent_model_local::models::{pick_with_runtimes, Measured, PickOptions};
use common::{idle, installed, mlx_model, runtime_catalogue};
use std::collections::BTreeSet;

#[test]
fn runtime_variants_are_chosen_together_with_the_model_and_explain_why() {
    let cat = runtime_catalogue();
    let ollama = installed("qwen-test:7b", &cat[0]);
    let opts = PickOptions::default();
    let pick = pick_with_runtimes(
        &idle(64),
        &[ollama],
        &[],
        &[mlx_model()],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    let chosen = pick.chosen.unwrap();
    assert_eq!(
        (
            chosen.tag.as_str(),
            chosen.runtime.as_str(),
            chosen.model.as_str()
        ),
        ("qwen-test:7b", "ollama", "qwen-test:7b")
    );
    assert!(
        chosen.rationale.contains("verified with opencode")
            && chosen.rationale.contains("preferred runtime order"),
        "{}",
        chosen.rationale
    );
    assert!(pick
        .alternatives
        .iter()
        .any(|c| c.runtime == "mlx" && c.model == "qwen-test-7b-4bit"));
}

#[test]
fn mlx_is_used_only_when_compatible_verified_present_and_within_memory() {
    let cat = runtime_catalogue();
    let opts = PickOptions::default();
    let mac = pick_with_runtimes(
        &idle(32),
        &[],
        &[],
        &[mlx_model()],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    assert_eq!(
        mac.chosen
            .as_ref()
            .map(|c| (c.runtime.as_str(), c.model.as_str())),
        Some(("mlx", "qwen-test-7b-4bit"))
    );
    let intel = pick_with_runtimes(
        &idle(32),
        &[],
        &[],
        &[mlx_model()],
        &cat,
        &Measured::new(),
        &opts,
        "macos-x86_64",
    );
    assert!(intel.chosen.is_none());
    assert!(intel
        .rejected
        .iter()
        .any(|r| r.runtime == "mlx" && r.reason.contains("requires macos-arm64")));
    let missing = pick_with_runtimes(
        &idle(32),
        &[],
        &[],
        &[],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    assert!(missing.chosen.is_none());
    assert!(missing
        .rejected
        .iter()
        .any(|r| r.runtime == "mlx" && r.reason.contains("not installed")));
    let small = pick_with_runtimes(
        &idle(8),
        &[],
        &[],
        &[mlx_model()],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    assert!(small.chosen.is_none());
    assert!(small
        .rejected
        .iter()
        .any(|r| r.runtime == "mlx" && r.reason.contains("too big")));
}

#[test]
fn codex_never_selects_an_mlx_runtime() {
    let cat = runtime_catalogue();
    let opts = PickOptions {
        harness: "codex".into(),
        allow_unverified: true,
        may_download: true,
        download_runtimes: Some(BTreeSet::from(["mlx".into()])),
        ..Default::default()
    };
    let pick = pick_with_runtimes(
        &idle(32),
        &[],
        &[],
        &[mlx_model()],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    assert!(pick.chosen.is_none());
    assert!(pick
        .rejected
        .iter()
        .any(|r| { r.runtime == "mlx" && r.reason.contains("OpenCode") }));
}

#[test]
fn download_permission_is_scoped_to_the_available_runtime() {
    let cat = runtime_catalogue();
    let opts = PickOptions {
        may_download: true,
        download_runtimes: Some(BTreeSet::from(["mlx".into()])),
        ..Default::default()
    };
    let pick = pick_with_runtimes(
        &idle(32),
        &[],
        &[],
        &[],
        &cat,
        &Measured::new(),
        &opts,
        "macos-arm64",
    );
    let chosen = pick.chosen.unwrap();
    assert_eq!(
        (chosen.runtime.as_str(), chosen.model.as_str()),
        ("mlx", "qwen-test-7b-4bit")
    );
    assert!(pick
        .rejected
        .iter()
        .any(|r| r.runtime == "ollama" && r.reason.contains("downloads are off")));
}

mod common;

use common::shipped;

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

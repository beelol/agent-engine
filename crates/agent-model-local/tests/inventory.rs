use agent_model_local::models::{
    canonical, check_url, configured_context, derived_tag, model_from, ollama_status, DEFAULT_URL,
};
use serde_json::{json, Value};

#[test]
fn ollama_is_only_addressed_on_loopback() {
    assert!(check_url("http://192.168.1.20:11434")
        .unwrap_err()
        .to_string()
        .contains("loopback"));
    assert!(check_url("https://127.0.0.1:11434").is_err());
    assert_eq!(
        check_url("http://[::1]:11434/").unwrap(),
        "http://[::1]:11434"
    );
    assert_eq!(
        check_url("http://localhost:4000").unwrap(),
        "http://localhost:4000"
    );
    assert_eq!(check_url(DEFAULT_URL).unwrap(), DEFAULT_URL);
    for other_host in [
        "http://localhost:11434@example.com",
        "http://127.0.0.1:11434@example.com/",
        "http://127.0.0.1@example.com",
        "http://user:pass@127.0.0.1:11434",
        "http://127.0.0.1:11434/?next=http://example.com",
        "http://127.0.0.1:11434/#x",
        "http://localhost.example.com:11434",
        "http://127.0.0.2:11434",
        "not a url",
    ] {
        assert!(check_url(other_host).is_err(), "{other_host}");
    }
    let refused = ollama_status(check_url("http://192.168.1.20:11434"), None);
    assert!(
        !refused.running
            && refused.url.starts_with("refused: ")
            && refused.detail == "Ollama is not installed"
    );
}

#[test]
fn tags_and_parameters_are_read() {
    assert_eq!(
        configured_context(
            "stop \"<|im_end|>\"\nnum_ctx                        65536\ntemperature 0.7"
        ),
        Some(65536)
    );
    assert_eq!(configured_context("temperature 0.7"), None);
    assert_eq!(
        derived_tag("overseer", "qwen3-coder:30b", 65536),
        "overseer/qwen3-coder-30b:64k"
    );
    assert_eq!(
        derived_tag("local", "someone/model:7b", 16384),
        "local/someone-model-7b:16k"
    );
    assert_eq!(
        (
            canonical("llama3"),
            canonical("qwen3-coder:30b"),
            canonical("overseer/x"),
            canonical("overseer/qwen3-coder-30b:64k")
        ),
        (
            "llama3:latest".to_string(),
            "qwen3-coder:30b".to_string(),
            "overseer/x:latest".to_string(),
            "overseer/qwen3-coder-30b:64k".to_string()
        )
    );
    let entry = json!({"name": "qwen3-coder:30b-64k", "size": 18556700444u64, "details": {"parent_model": "qwen3-coder:30b", "family": "qwen3moe", "parameter_size": "30.5B", "quantization_level": "Q4_K_M", "context_length": 262144}, "capabilities": ["completion", "tools"]});
    let show = json!({"parameters": "num_ctx 65536", "capabilities": ["completion", "tools"], "model_info": {"general.architecture": "qwen3moe", "general.parameter_count": 30532122624u64, "qwen3moe.block_count": 48, "qwen3moe.context_length": 262144, "qwen3moe.attention.head_count_kv": 4, "qwen3moe.attention.key_length": 128, "qwen3moe.attention.value_length": 128}});
    let m = model_from(&entry, &show);
    assert_eq!(
        (
            m.base.as_str(),
            m.configured_context,
            m.max_context,
            m.parameters
        ),
        (
            "qwen3-coder:30b",
            Some(65536),
            Some(262144),
            Some(30532122624)
        )
    );
    assert_eq!(m.geometry.unwrap().kv_bytes_per_token(), 98_304);
    // With no answer from /api/show the facts from the list are kept and the rest is unknown.
    let bare = model_from(&entry, &Value::Null);
    assert_eq!(
        (
            bare.geometry,
            bare.configured_context,
            bare.capabilities.len()
        ),
        (None, None, 2)
    );
}

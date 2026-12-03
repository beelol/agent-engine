use crate::fake_ollama::{FakeOllama, Reply};
use agent_model_local::models::{
    canonical, check_url, configured_context, derived_tag, model_from, ollama_status, DEFAULT_URL,
};
use agent_model_local::models::{
    find_program, get, installed_models, inventory, loaded, models_dir, post, program_candidates,
};
use agent_model_local::sys::{Memory, Pressure, GIB};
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

/// Ollama with two installed models, one of them loaded. `/api/show` knows only the first.
fn ollama_with_two_models() -> FakeOllama {
    FakeOllama::start(|request| match request.path.as_str() {
        "/api/version" => Reply::json(json!({"version": "0.34.2"})),
        "/api/tags" => Reply::json(json!({"models": [
            {"name": "qwen3-coder:30b-64k", "size": 18556700444u64, "details": {"parent_model": "qwen3-coder:30b", "family": "qwen3moe"}},
            {"name": "mystery:latest", "size": 5, "details": {}},
        ]})),
        "/api/show" if request.body["model"] == "qwen3-coder:30b-64k" => Reply::json(json!({
            "parameters": "num_ctx 65536",
            "capabilities": ["completion", "tools"],
            "model_info": {"general.architecture": "qwen3moe", "qwen3moe.block_count": 48, "qwen3moe.context_length": 262144, "qwen3moe.attention.head_count_kv": 4, "qwen3moe.attention.key_length": 128, "qwen3moe.attention.value_length": 128},
        })),
        "/api/ps" => Reply::json(json!({"models": [
            {"name": "qwen3-coder:30b-64k", "size": 25411736042u64, "size_vram": 25411736042u64, "context_length": 65536, "expires_at": "2030-01-01T00:00:00Z"},
            {"name": "mystery:latest"},
        ]})),
        _ => Reply::not_found(),
    })
}

/// An address on loopback where nothing listens.
fn nothing_listening() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[test]
fn installed_models_are_listed_with_what_show_says_about_each() {
    let ollama = ollama_with_two_models();
    let models = installed_models(&ollama.url).unwrap();

    assert_eq!(models.len(), 2);
    assert_eq!(
        (
            models[0].tag.as_str(),
            models[0].base.as_str(),
            models[0].size,
            models[0].configured_context,
            models[0].max_context
        ),
        (
            "qwen3-coder:30b-64k",
            "qwen3-coder:30b",
            18556700444,
            Some(65536),
            Some(262144)
        )
    );
    assert_eq!(models[0].capabilities, ["completion", "tools"]);
    assert!(models[0].geometry.is_some());
    // `/api/show` answered 404 for the second: what the list says is kept, the rest is unknown.
    assert_eq!(
        (
            models[1].tag.as_str(),
            models[1].base.as_str(),
            models[1].size
        ),
        ("mystery:latest", "mystery:latest", 5)
    );
    assert!(models[1].geometry.is_none() && models[1].capabilities.is_empty());

    let asked: Vec<Value> = ollama
        .requests_to("/api/show")
        .into_iter()
        .map(|request| request.body)
        .collect();
    assert_eq!(
        asked,
        [
            json!({"model": "qwen3-coder:30b-64k"}),
            json!({"model": "mystery:latest"})
        ]
    );

    let empty = FakeOllama::start(|_| Reply::json(json!({})));
    assert!(installed_models(&empty.url).unwrap().is_empty());
    assert!(installed_models(&nothing_listening()).is_err());
}

#[test]
fn loaded_models_are_read_from_ollamas_own_list() {
    let ollama = ollama_with_two_models();
    let now = loaded(&ollama.url).unwrap();

    assert_eq!(now.len(), 2);
    assert_eq!(
        (
            now[0].tag.as_str(),
            now[0].size,
            now[0].size_vram,
            now[0].context,
            now[0].expires_at.as_deref()
        ),
        (
            "qwen3-coder:30b-64k",
            25411736042,
            Some(25411736042),
            Some(65536),
            Some("2030-01-01T00:00:00Z")
        )
    );
    assert_eq!(
        (
            now[1].tag.as_str(),
            now[1].size,
            now[1].size_vram,
            now[1].context,
            now[1].expires_at.as_deref()
        ),
        ("mystery:latest", 0, None, None, None)
    );

    let empty = FakeOllama::start(|_| Reply::json(json!({})));
    assert!(loaded(&empty.url).unwrap().is_empty());

    let failing = FakeOllama::start(|_| Reply::text(500, "boom"));
    assert_eq!(
        loaded(&failing.url).unwrap_err().to_string(),
        "Ollama answered 500: boom"
    );
}

#[test]
fn the_status_says_whether_ollama_runs_and_where_it_is_installed() {
    let ollama = ollama_with_two_models();
    let program = std::path::PathBuf::from("/somewhere/ollama");

    let running = ollama_status(Ok(ollama.url.clone()), Some(program.clone()));
    assert!(running.running);
    assert_eq!(running.version.as_deref(), Some("0.34.2"));
    assert_eq!(running.installed.as_deref(), Some("/somewhere/ollama"));
    assert_eq!(running.url, ollama.url);
    assert_eq!(running.detail, "Ollama is running");

    let found_running = ollama_status(Ok(ollama.url.clone()), None);
    assert_eq!(
        (found_running.installed, found_running.detail.as_str()),
        (None, "Ollama is running")
    );

    let stopped = ollama_status(Ok(nothing_listening()), Some(program));
    assert!(!stopped.running && stopped.version.is_none());
    assert!(
        stopped
            .detail
            .starts_with("Ollama is installed but not running (Ollama is not answering: "),
        "{}",
        stopped.detail
    );

    let absent = ollama_status(Ok(nothing_listening()), None);
    assert_eq!(absent.detail, "Ollama is not installed");
}

#[test]
fn the_inventory_holds_the_machine_and_what_ollama_has() {
    let ollama = ollama_with_two_models();
    let memory = Memory {
        total: 64 * GIB,
        available: 32 * GIB,
        pressure: Pressure::Normal,
        level: None,
        source: "test".into(),
    };

    let mut asked_about = None;
    let full = inventory(Ok(memory), Ok(ollama.url.clone()), None, |dir| {
        asked_about = Some(dir.to_path_buf());
        Some(42)
    });
    assert_eq!(full.memory.as_ref().map(|m| m.total), Some(64 * GIB));
    assert!(full.memory_error.is_none() && full.ollama.running);
    assert_eq!((full.models.len(), full.loaded.len()), (2, 2));
    assert_eq!(full.disk_free, Some(42));
    assert_eq!(asked_about, Some(models_dir()));
    assert_eq!(full.models_dir, models_dir().display().to_string());

    let bare = inventory(
        Err(anyhow::anyhow!("no reading")),
        Ok(nothing_listening()),
        None,
        |_| None,
    );
    assert!(bare.memory.is_none());
    assert_eq!(bare.memory_error.as_deref(), Some("no reading"));
    assert!(!bare.ollama.running && bare.models.is_empty() && bare.loaded.is_empty());
    assert_eq!(bare.disk_free, None);
}

#[test]
fn the_program_is_looked_for_in_the_usual_places_then_on_the_path() {
    let candidates = program_candidates();
    let usual = [
        "/Applications/Ollama.app/Contents/Resources/ollama",
        "/usr/local/bin/ollama",
        "/opt/homebrew/bin/ollama",
        "/usr/bin/ollama",
    ];
    assert!(candidates
        .iter()
        .take(4)
        .map(|path| path.to_str().unwrap())
        .eq(usual));

    let path = std::env::var("PATH").unwrap_or_default();
    let on_path: Vec<std::path::PathBuf> = path
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::Path::new(dir).join("ollama"))
        .collect();
    assert_eq!(candidates[4..], on_path[..]);

    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("ollama");
    std::fs::write(&program, "").unwrap();
    let found = find_program(vec![
        dir.path().join("missing"),
        dir.path().to_path_buf(),
        program.clone(),
        dir.path().join("later"),
    ]);
    assert_eq!(found, Some(program));
    assert_eq!(find_program(vec![dir.path().join("missing")]), None);
}

#[test]
fn models_are_kept_where_ollama_is_told_or_under_the_home_folder() {
    let expected = match std::env::var_os("OLLAMA_MODELS") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join(".ollama/models"),
    };
    assert_eq!(models_dir(), expected);
}

#[test]
fn ollamas_refusals_are_quoted_briefly_and_a_plain_answer_is_no_json() {
    let long = "x".repeat(300);
    let ollama = FakeOllama::start(move |request| match request.path.as_str() {
        "/plain" => Reply::text(200, "pong"),
        _ => Reply::text(500, &long),
    });

    assert_eq!(get(&ollama.url, "/plain", 2).unwrap(), Value::Null);
    let refusal = post(&ollama.url, "/api/show", &json!({}), 2).unwrap_err();
    assert_eq!(
        refusal.to_string(),
        format!("Ollama answered 500: {}", "x".repeat(200))
    );
}

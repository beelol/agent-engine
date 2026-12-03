use crate::common::{idle, installed, mem, shipped};
use crate::fake_ollama::{FakeOllama, Reply};
use agent_model_local::models::{
    approve_with, ensure_tag, headroom, load_guarded, must_stop_load, unload, Geometry, Loaded,
    Measured, Model, PickOptions,
};
use agent_model_local::sys::{Memory, Pressure, GIB};
use serde_json::{json, Value};
use std::time::Duration;

#[test]
fn the_guard_refuses_anything_over_the_budget() {
    let cat = shipped();
    let e30 = cat.iter().find(|e| e.tag == "qwen3-coder:30b").unwrap();
    let huge = Model {
        tag: "qwen3.5:122b".into(),
        base: "qwen3.5:122b".into(),
        size: 81_400_000_000,
        family: None,
        parameter_size: Some("125.1B".into()),
        parameters: Some(125_086_497_008),
        quantization: None,
        max_context: Some(262144),
        configured_context: None,
        capabilities: vec!["tools".into()],
        geometry: Some(Geometry {
            kv_heads_per_layer: vec![2; 12],
            key_length: 256,
            value_length: 256,
        }),
    };
    let models = vec![installed("qwen3-coder:30b", e30), huge];
    let o = PickOptions::default();
    let err = approve_with(
        &idle(128),
        "qwen3.5:122b",
        16384,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &o,
    )
    .unwrap_err()
    .to_string();
    assert!(err.starts_with("qwen3.5:122b is too big to load: 77.2 GiB at a 16k context is over the budget of 51.2 GiB"), "{err}");
    // Not even at the 50% maximum, and not when the user allows unverified models.
    let widest = PickOptions {
        ceiling_percent: 50,
        allow_unverified: true,
        ..Default::default()
    };
    assert!(approve_with(
        &idle(128),
        "qwen3.5:122b",
        16384,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &widest
    )
    .is_err());
    let ok = approve_with(
        &idle(128),
        "qwen3-coder:30b",
        65536,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &o,
    )
    .unwrap();
    assert_eq!(ok["measured"], false);
    // The same model is refused when memory is short now, and allowed again when it is the
    // copy that is already loaded.
    assert!(approve_with(
        &mem(128, 30.0),
        "qwen3-coder:30b",
        65536,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &o
    )
    .is_err());
    let held = [Loaded {
        tag: "qwen3-coder:30b".into(),
        size: 25_411_736_042,
        size_vram: None,
        context: Some(65536),
        expires_at: None,
    }];
    assert_eq!(
        approve_with(
            &mem(128, 30.0),
            "qwen3-coder:30b",
            65536,
            &models,
            &held,
            &cat,
            &Measured::new(),
            &o
        )
        .unwrap()["already_loaded"],
        true
    );
    // The loaded copy may carry another tag of the same base (a tag that sets the context).
    let mut tagged = installed("qwen3-coder:30b-64k", e30);
    tagged.configured_context = Some(65536);
    let both = vec![installed("qwen3-coder:30b", e30), tagged];
    let held = [Loaded {
        tag: "qwen3-coder:30b-64k".into(),
        size: 25_411_736_042,
        size_vram: None,
        context: Some(65536),
        expires_at: None,
    }];
    assert_eq!(
        approve_with(
            &mem(128, 30.0),
            "qwen3-coder:30b",
            65536,
            &both,
            &held,
            &cat,
            &Measured::new(),
            &o
        )
        .unwrap()["already_loaded"],
        true
    );
    // A copy loaded with a shorter context does not count: the longer one needs more memory.
    let short = [Loaded {
        tag: "qwen3-coder:30b-64k".into(),
        size: 20_000_000_000,
        size_vram: None,
        context: Some(16384),
        expires_at: None,
    }];
    assert!(approve_with(
        &mem(128, 30.0),
        "qwen3-coder:30b",
        65536,
        &both,
        &short,
        &cat,
        &Measured::new(),
        &o
    )
    .is_err());
    // Unknown size: refused, never assumed small.
    let err = approve_with(
        &idle(128),
        "mystery:latest",
        16384,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &o,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("its size is unknown"), "{err}");
    assert!(approve_with(
        &Memory {
            pressure: Pressure::Critical,
            ..idle(128)
        },
        "qwen3-coder:30b",
        16384,
        &models,
        &[],
        &cat,
        &Measured::new(),
        &o
    )
    .is_err());
    // A second, different model loads only when both fit the share together.
    let e14 = cat.iter().find(|e| e.tag == "qwen2.5-coder:14b").unwrap();
    let three = vec![
        installed("qwen3-coder:30b", e30),
        installed("qwen2.5-coder:14b", e14),
        models[1].clone(),
    ];
    let big = [Loaded {
        tag: "qwen3-coder:30b".into(),
        size: 40 * GIB,
        size_vram: None,
        context: Some(131072),
        expires_at: None,
    }];
    let err = approve_with(
        &mem(128, 70.0),
        "qwen2.5-coder:14b",
        32768,
        &three,
        &big,
        &cat,
        &Measured::new(),
        &o,
    )
    .unwrap_err()
    .to_string();
    assert_eq!(err, "qwen2.5-coder:14b does not fit beside qwen3-coder:30b: 15.4 GiB and 40 GiB together are over 40% of 128 GiB (51.2 GiB)");
    let small = [Loaded {
        tag: "qwen3-coder:30b".into(),
        size: 25 * GIB,
        size_vram: None,
        context: Some(65536),
        expires_at: None,
    }];
    assert!(
        approve_with(
            &mem(128, 70.0),
            "qwen2.5-coder:14b",
            32768,
            &three,
            &small,
            &cat,
            &Measured::new(),
            &o
        )
        .is_ok(),
        "25 and 15.4 GiB fit 51.2 GiB"
    );
}

#[test]
fn a_load_is_stopped_when_memory_runs_short() {
    let headroom = headroom(128 * GIB, None);
    assert!(must_stop_load(&mem(128, 20.0), headroom).is_none());
    assert!(must_stop_load(&mem(128, 6.0), headroom)
        .unwrap()
        .contains("under half the headroom of 12.8 GiB"));
    assert!(must_stop_load(
        &Memory {
            pressure: Pressure::Critical,
            ..mem(128, 60.0)
        },
        headroom
    )
    .unwrap()
    .contains("critical"));
}

/// Ollama that creates every tag asked for except an 8k one, and loads slowly.
fn ollama_that_creates_and_loads() -> FakeOllama {
    FakeOllama::start(|request| match request.path.as_str() {
        "/api/create" if request.body["model"] == "local/qwen3-coder-30b:8k" => {
            Reply::json(json!({"status": "failed"}))
        }
        "/api/create" => Reply::json(json!({"status": "success"})),
        "/api/generate" if request.body["model"] == "broken:1b" => Reply::text(500, "boom"),
        "/api/generate" if request.body["keep_alive"] == 0 => Reply::json(json!({"done": true})),
        "/api/generate" if request.body["model"] == "slow:1b" => {
            Reply::json(json!({"done": true})).after(Duration::from_millis(400))
        }
        "/api/generate" => Reply::json(json!({"done": true})),
        _ => Reply::not_found(),
    })
}

#[test]
fn the_tag_to_run_is_an_installed_one_or_is_created_from_the_base() {
    let ollama = ollama_that_creates_and_loads();
    let cat = shipped();
    let e30 = cat.iter().find(|e| e.tag == "qwen3-coder:30b").unwrap();
    let mut at_64k = installed("qwen3-coder:30b-64k", e30);
    at_64k.configured_context = Some(65536);
    let models = vec![installed("qwen3-coder:30b", e30), at_64k];
    let ensure = |models: &[Model], tag: &str, base: &str, context: u64| {
        ensure_tag(&ollama.url, "local", models, tag, base, context).map_err(|e| e.to_string())
    };

    // The tag itself already sets the context, or another tag of the same base does.
    assert_eq!(
        ensure(&models, "qwen3-coder:30b-64k", "qwen3-coder:30b", 65536),
        Ok("qwen3-coder:30b-64k".to_string())
    );
    assert_eq!(
        ensure(&models, "qwen3-coder:30b", "qwen3-coder:30b", 65536),
        Ok("qwen3-coder:30b-64k".to_string())
    );
    assert!(ollama.requests().is_empty(), "nothing had to be created");

    // No installed tag sets 16k: one is created from the base.
    assert_eq!(
        ensure(&models, "qwen3-coder:30b-64k", "qwen3-coder:30b", 16384),
        Ok("local/qwen3-coder-30b:16k".to_string())
    );
    assert_eq!(
        ollama.requests_to("/api/create")[0].body,
        json!({"model": "local/qwen3-coder-30b:16k", "from": "qwen3-coder:30b", "parameters": {"num_ctx": 16384}, "stream": false})
    );

    // The base itself is not installed: the tag is created from the tag asked for.
    let only_derived = vec![models[1].clone()];
    assert_eq!(
        ensure(
            &only_derived,
            "qwen3-coder:30b-64k",
            "qwen3-coder:30b",
            32768
        ),
        Ok("local/qwen3-coder-30b:32k".to_string())
    );
    assert_eq!(
        ollama.requests_to("/api/create")[1].body["from"],
        "qwen3-coder:30b-64k"
    );

    assert_eq!(
        ensure(&models, "nope:1b", "nope:1b", 16384),
        Err("nope:1b is not installed".to_string())
    );
    let failing = FakeOllama::start(|_| Reply::text(500, "boom"));
    let refused = ensure_tag(
        &failing.url,
        "local",
        &models,
        "qwen3-coder:30b",
        "qwen3-coder:30b",
        16384,
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "Ollama answered 500: boom"
    );
    assert_eq!(
        ensure(&models, "qwen3-coder:30b", "qwen3-coder:30b", 8192),
        Err(r#"Ollama did not create local/qwen3-coder-30b:8k: {"status":"failed"}"#.to_string())
    );
}

#[test]
fn unloading_asks_ollama_to_keep_the_model_for_no_time() {
    let ollama = ollama_that_creates_and_loads();
    unload(&ollama.url, "qwen3-coder:30b").unwrap();
    assert_eq!(
        ollama.requests_to("/api/generate")[0].body,
        json!({"model": "qwen3-coder:30b", "keep_alive": 0})
    );

    let failing = FakeOllama::start(|_| Reply::text(500, "boom"));
    assert_eq!(
        unload(&failing.url, "qwen3-coder:30b")
            .unwrap_err()
            .to_string(),
        "Ollama answered 500: boom"
    );
}

#[test]
fn a_guarded_load_reports_what_it_sampled() {
    let ollama = ollama_that_creates_and_loads();
    let headroom = headroom(128 * GIB, None);

    // The answer comes before the first sample is due.
    let quick = load_guarded(
        &ollama.url,
        "quick:1b",
        16384,
        headroom,
        "10m",
        Duration::from_secs(30),
        || panic!("memory is not read before the first sample is due"),
        |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(
        (
            &quick["tag"],
            &quick["context"],
            &quick["samples"],
            &quick["lowest_available"]
        ),
        (&json!("quick:1b"), &json!(16384), &json!(0), &Value::Null)
    );
    assert_eq!(
        ollama.requests_to("/api/generate")[0].body,
        json!({"model": "quick:1b", "prompt": "", "keep_alive": "10m", "options": {"num_ctx": 16384}})
    );

    // A slow load is sampled while it runs.
    let mut readings = vec![mem(128, 60.0), mem(128, 40.0)];
    let mut numbers = Vec::new();
    let slow = load_guarded(
        &ollama.url,
        "slow:1b",
        16384,
        headroom,
        "10m",
        Duration::from_millis(20),
        || {
            Ok(if readings.len() > 1 {
                readings.remove(0)
            } else {
                readings[0].clone()
            })
        },
        |_, number| {
            numbers.push(number);
            Ok(())
        },
    )
    .unwrap();
    let samples = slow["samples"].as_u64().unwrap();
    assert!(samples >= 2, "{samples} samples");
    assert_eq!(numbers, (1..=samples).collect::<Vec<_>>());
    assert_eq!(slow["lowest_available"], json!(40 * GIB));

    let broken = load_guarded(
        &ollama.url,
        "broken:1b",
        16384,
        headroom,
        "10m",
        Duration::from_secs(30),
        || Ok(mem(128, 60.0)),
        |_, _| Ok(()),
    );
    assert_eq!(broken.unwrap_err().to_string(), "Ollama answered 500: boom");
}

#[test]
fn a_guarded_load_is_cancelled_and_unloaded_when_memory_runs_short() {
    let ollama = ollama_that_creates_and_loads();
    let headroom = headroom(128 * GIB, None);
    let load = |memory: &mut dyn FnMut() -> anyhow::Result<Memory>,
                sampled: &mut dyn FnMut(&Memory, u64) -> anyhow::Result<()>| {
        load_guarded(
            &ollama.url,
            "slow:1b",
            16384,
            headroom,
            "10m",
            Duration::from_millis(20),
            memory,
            sampled,
        )
        .map_err(|e| e.to_string())
    };

    let short = load(&mut || Ok(mem(128, 6.0)), &mut |_, _| Ok(()));
    assert_eq!(
        short,
        Err("the load of slow:1b was cancelled and the model unloaded: available memory fell to 6 GiB, under half the headroom of 12.8 GiB".to_string())
    );
    let unloads: Vec<Value> = ollama
        .requests_to("/api/generate")
        .into_iter()
        .filter(|request| request.body["keep_alive"] == 0)
        .map(|request| request.body)
        .collect();
    assert_eq!(unloads, [json!({"model": "slow:1b", "keep_alive": 0})]);

    // A memory reading that fails, or a sample the caller refuses, ends the load with that error.
    let unreadable = load(&mut || Err(anyhow::anyhow!("no reading")), &mut |_, _| {
        Ok(())
    });
    assert_eq!(unreadable, Err("no reading".to_string()));
    let refused = load(&mut || Ok(mem(128, 60.0)), &mut |_, _| {
        Err(anyhow::anyhow!("stop"))
    });
    assert_eq!(refused, Err("stop".to_string()));
}

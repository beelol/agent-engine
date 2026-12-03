mod common;

use agent_model_local::models::{
    approve_with, headroom, must_stop_load, Geometry, Loaded, Measured, Model, PickOptions,
};
use agent_model_local::sys::{Memory, Pressure, GIB};
use common::{idle, installed, mem, shipped};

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

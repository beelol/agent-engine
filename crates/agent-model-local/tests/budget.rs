mod common;

use agent_model_local::models::{approve_with, budget, estimate, Geometry, Measured, PickOptions};
use agent_model_local::sys::{gib, Memory, Pressure, GIB};
use common::{idle, installed, mem, shipped};
use serde_json::json;

#[test]
fn kv_cache_per_token_for_both_shapes() {
    let qwen3 = Geometry::from_model_info(&json!({"general.architecture": "qwen3moe", "qwen3moe.block_count": 48, "qwen3moe.attention.head_count_kv": 4, "qwen3moe.attention.key_length": 128, "qwen3moe.attention.value_length": 128})).unwrap();
    assert_eq!(qwen3.kv_bytes_per_token(), 98_304);
    // Older models give no key length: the embedding width over the head count is used.
    let qwen25 = Geometry::from_model_info(&json!({"general.architecture": "qwen2", "qwen2.block_count": 48, "qwen2.attention.head_count_kv": 8, "qwen2.attention.head_count": 40, "qwen2.embedding_length": 5120})).unwrap();
    assert_eq!(qwen25.kv_bytes_per_token(), 196_608);
    // Hybrid attention: a list per layer, zero where a layer keeps no cache.
    let mut per_layer = vec![0u64; 40];
    for i in (3..40).step_by(4) {
        per_layer[i] = 2;
    }
    let qwen35 = Geometry::from_model_info(&json!({"general.architecture": "qwen35moe", "qwen35moe.block_count": 40, "qwen35moe.attention.head_count_kv": per_layer, "qwen35moe.attention.key_length": 256, "qwen35moe.attention.value_length": 256})).unwrap();
    assert_eq!(qwen35.kv_bytes_per_token(), 10 * 2 * 512 * 2);
    assert!(
        Geometry::from_model_info(&json!({"general.architecture": "x"})).is_none(),
        "unknown geometry stays unknown"
    );
}

#[test]
fn the_estimate_is_within_15_percent_of_the_measured_size() {
    let e = shipped()
        .into_iter()
        .find(|e| e.tag == "qwen3-coder:30b")
        .unwrap();
    let est = estimate(e.disk_bytes, e.geometry.as_ref(), 65536).unwrap();
    assert_eq!(gib(est), 24.3);
    let measured = 25_411_736_042u64; // Ollama's own number on 2026-09-26, 65,536-token context
    assert!((est.abs_diff(measured) as f64 / measured as f64) < 0.15);
    assert!(
        estimate(e.disk_bytes, None, 65536).is_none(),
        "no geometry, no estimate"
    );
}

#[test]
fn the_systems_own_free_level_is_a_third_bound() {
    let o = PickOptions::default();
    let at = |available: f64, level: i64| Memory {
        level: Some(level),
        ..mem(128, available)
    };
    // An idle machine (75% free by the system's count): 30 points above the floor are 38.4 GiB.
    let idle = budget(&at(115.2, 75), &o, 0);
    assert_eq!(
        (
            gib(idle.ceiling_share),
            gib(idle.ceiling_now),
            idle.ceiling_level.map(gib),
            gib(idle.budget)
        ),
        (51.2, 102.4, Some(38.4), 38.4)
    );
    // The same machine when busy: 30.5 GiB read as available and the level was 47%. The
    // two older terms allowed 17.7 GiB, and a 14.2 GiB load took the system to its warning.
    let busy = budget(&at(30.5, 47), &o, 0);
    assert_eq!(
        (
            gib(busy.ceiling_now),
            busy.ceiling_level.map(gib),
            gib(busy.budget)
        ),
        (17.7, Some(2.6), 2.6)
    );
    // At the floor and under it nothing new fits; a copy that is already loaded still does.
    assert_eq!(budget(&at(30.0, 45), &o, 0).budget, 0);
    assert_eq!(budget(&at(30.0, 12), &o, 0).budget, 0);
    assert_eq!(
        gib(budget(&at(10.0, 40), &o, 24 * GIB).budget),
        21.2,
        "what it already holds is not taken twice"
    );
    // Where the system gives no level (Linux, fixtures) the two terms decide alone.
    assert_eq!(
        (
            budget(&mem(128, 30.5), &o, 0).ceiling_level,
            gib(budget(&mem(128, 30.5), &o, 0).budget)
        ),
        (None, 17.7)
    );
    // The refusal says all three.
    let cat = shipped();
    let e14 = cat.iter().find(|e| e.tag == "qwen2.5-coder:14b").unwrap();
    let err = approve_with(
        &at(30.5, 47),
        "qwen2.5-coder:14b",
        32768,
        &[installed("qwen2.5-coder:14b", e14)],
        &[],
        &cat,
        &Measured::new(),
        &o,
    )
    .unwrap_err()
    .to_string();
    assert_eq!(err, "qwen2.5-coder:14b is too big to load: 15.4 GiB at a 32k context is over the budget of 2.6 GiB (40% of 128 GiB is 51.2 GiB; 30.5 GiB available minus 12.8 GiB headroom is 17.7 GiB; the system counts 47% of memory as free and 45% is kept free, which leaves 2.6 GiB)");
}

#[test]
fn the_budget_has_two_terms_and_a_hard_ceiling() {
    let o = PickOptions::default();
    let b = budget(&idle(128), &o, 0);
    assert_eq!((gib(b.ceiling_share), gib(b.headroom)), (51.2, 12.8));
    assert_eq!(gib(b.budget), 51.2, "the share decides on an idle machine");
    let busy = budget(&mem(128, 28.0), &o, 0);
    assert_eq!(
        gib(busy.budget),
        15.2,
        "with 100 GiB in use, what is free now decides"
    );
    assert_eq!(
        gib(budget(&idle(8), &o, 0).headroom),
        4.0,
        "headroom is never under 4 GiB"
    );
    let greedy = budget(
        &idle(128),
        &PickOptions {
            ceiling_percent: 80,
            ..Default::default()
        },
        0,
    );
    assert_eq!(
        greedy.ceiling_percent, 50,
        "the ceiling never goes over 50%"
    );
    let warn = budget(
        &Memory {
            pressure: Pressure::Warn,
            ..idle(128)
        },
        &o,
        0,
    );
    assert_eq!(warn.ceiling_percent, 30);
    let critical = budget(
        &Memory {
            pressure: Pressure::Critical,
            ..idle(128)
        },
        &o,
        0,
    );
    assert_eq!(critical.budget, 0);
    assert_eq!(
        gib(budget(&mem(128, 20.0), &o, 24 * GIB).ceiling_now),
        31.2,
        "a copy that is already loaded is not counted twice"
    );
}

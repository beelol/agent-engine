use crate::common::{all_verified, downloads, idle, installed, line, mem, shipped};
use agent_model_local::models::{context_steps, pick, Geometry, Measured, Model, PickOptions};
use agent_model_local::sys::{gib, GIB};
use std::collections::BTreeSet;

#[test]
fn contexts_halve_from_the_target_to_the_floor() {
    assert_eq!(
        context_steps(65536, 16384, 262144),
        vec![65536, 32768, 16384]
    );
    assert_eq!(context_steps(65536, 16384, 32768), vec![32768, 16384]);
    assert_eq!(
        context_steps(131072, 16384, 262144),
        vec![131072, 65536, 32768, 16384]
    );
    assert!(context_steps(65536, 16384, 8192).is_empty());
}

/// Worked examples: machine profiles with memory otherwise free and a 40% ceiling.
#[test]
fn the_worked_examples_for_16_32_64_and_128_gib() {
    let cat = all_verified();
    let picks = |total: u64| -> Vec<String> {
        let p = pick(&idle(total), &[], &[], &cat, &Measured::new(), &downloads());
        p.chosen
            .iter()
            .chain(p.alternatives.iter())
            .map(line)
            .collect()
    };
    let p16 = picks(16);
    assert_eq!(
        &p16[..3],
        [
            "qwen2.5-coder:3b at 32k",
            "qwen2.5-coder:1.5b at 32k",
            "qwen2.5-coder:7b at 16k"
        ],
        "16 GiB, budget 6.4 GiB"
    );
    let p32 = picks(32);
    assert_eq!(
        &p32[..2],
        ["qwen2.5-coder:7b at 32k", "qwen2.5-coder:3b at 32k"],
        "32 GiB, budget 12.8 GiB"
    );
    assert!(
        p32.contains(&"qwen2.5-coder:14b at 16k".to_string()),
        "the 14B fits only at 16k, so it comes after those at 32k"
    );
    let p64 = picks(64);
    assert_eq!(p64[0], "qwen3-coder:30b at 64k", "64 GiB, budget 25.6 GiB");
    assert!(
        !p64.iter()
            .any(|l| l.starts_with("qwen2.5-coder:32b at 32k")),
        "27.6 GiB does not fit 25.6 GiB"
    );
    let p128 = picks(128);
    assert_eq!(
        &p128[..3],
        [
            "qwen3-coder:30b at 64k",
            "qwen3-coder:30b at 64k",
            "qwen2.5-coder:32b at 32k"
        ],
        "128 GiB, budget 51.2 GiB"
    );
    let p128_runtime = pick(&idle(128), &[], &[], &cat, &Measured::new(), &downloads());
    let order: Vec<(&str, &str)> = p128_runtime
        .chosen
        .iter()
        .chain(p128_runtime.alternatives.iter())
        .map(|choice| (choice.tag.as_str(), choice.runtime.as_str()))
        .collect();
    assert_eq!(
        &order[..3],
        [
            ("qwen3-coder:30b", "ollama"),
            ("qwen3-coder:30b", "mlx"),
            ("qwen2.5-coder:32b", "ollama")
        ]
    );
    // Never above the budget, on any profile.
    for total in [8, 16, 24, 32, 48, 64, 96, 128] {
        let p = pick(&idle(total), &[], &[], &cat, &Measured::new(), &downloads());
        for c in p.chosen.iter().chain(p.alternatives.iter()) {
            assert!(c.bytes <= c.budget.budget, "{} on {total} GiB", line(c));
        }
    }
}

#[test]
fn a_raised_target_gives_the_longer_context_when_it_fits() {
    let p = pick(
        &idle(128),
        &[],
        &[],
        &all_verified(),
        &Measured::new(),
        &PickOptions {
            context_target: 131072,
            ..downloads()
        },
    );
    let c = p.chosen.unwrap();
    assert_eq!(
        (line(&c).as_str(), gib(c.bytes)),
        ("qwen3-coder:30b at 128k", 30.3)
    );
}

#[test]
fn with_100_gib_in_use_the_pick_drops_to_the_14b_at_16k() {
    let cat = all_verified();
    let models: Vec<Model> = cat
        .iter()
        .filter(|e| ["qwen3-coder:30b", "qwen2.5-coder:14b"].contains(&e.tag.as_str()))
        .map(|e| installed(&e.tag, e))
        .collect();
    let p = pick(
        &mem(128, 28.0),
        &models,
        &[],
        &cat,
        &Measured::new(),
        &PickOptions::default(),
    );
    assert_eq!(line(p.chosen.as_ref().unwrap()), "qwen2.5-coder:14b at 16k");
    let big = p
        .rejected
        .iter()
        .find(|r| r.tag == "qwen3-coder:30b")
        .unwrap();
    assert!(
        big.reason
            .starts_with("too big: 19.8 GiB at a 16k context is over the budget of 15.2 GiB"),
        "{}",
        big.reason
    );
    assert!(p
        .rejected
        .iter()
        .any(|r| r.tag == "qwen2.5-coder:7b" && r.reason.starts_with("not installed")));
}

#[test]
fn only_verified_models_with_tools_are_picked_on_their_own() {
    let cat = shipped();
    let mut models: Vec<Model> = cat.iter().map(|e| installed(&e.tag, e)).collect();
    let p = pick(
        &idle(32),
        &models,
        &[],
        &cat,
        &Measured::new(),
        &PickOptions::default(),
    );
    assert!(
        p.chosen.is_none(),
        "on 32 GiB nothing verified fits: {:?}",
        p.chosen.map(|c| line(&c))
    );
    // Every size of qwen2.5-coder failed its check on 2026-09-26, each with its reason.
    assert!(p.rejected.iter().any(|r| r.tag == "qwen2.5-coder:14b"
        && r.reason
            .starts_with("failed its check with opencode: wrote its tool calls as text")));
    assert!(p.rejected.iter().any(|r| r.tag == "qwen2.5-coder:7b" && r.reason == "failed its check with opencode: said done without calling a tool; nothing was written"));
    assert_eq!(
        p.rejected
            .iter()
            .filter(|r| r.reason.starts_with("failed its check with opencode"))
            .count(),
        6,
        "five Ollama sizes and the qualified MLX variant failed"
    );
    assert_eq!(
        cat.iter()
            .filter(|e| e.verified_with("opencode"))
            .map(|e| e.tag.as_str())
            .collect::<Vec<_>>(),
        ["qwen3-coder:30b"],
        "the one model that passed"
    );
    assert!(p
        .rejected
        .iter()
        .any(|r| r.tag == "qwen3-coder:30b" && r.reason.starts_with("too big")));
    let p = pick(
        &idle(128),
        &models,
        &[],
        &cat,
        &Measured::new(),
        &PickOptions::default(),
    );
    assert_eq!(line(&p.chosen.unwrap()), "qwen3-coder:30b at 64k");
    assert!(p.alternatives.is_empty());
    // The user may allow unverified models; tool calling is still required.
    models
        .iter_mut()
        .find(|m| m.tag == "qwen2.5-coder:7b")
        .unwrap()
        .capabilities = vec!["completion".into()];
    let p = pick(
        &idle(32),
        &models,
        &[],
        &cat,
        &Measured::new(),
        &PickOptions {
            allow_unverified: true,
            ..Default::default()
        },
    );
    let chosen = p.chosen.unwrap();
    assert_eq!(line(&chosen), "qwen2.5-coder:3b at 32k");
    assert!(
        chosen.rationale.contains("owner allowed unverified model"),
        "{}",
        chosen.rationale
    );
    assert!(p
        .rejected
        .iter()
        .any(|r| r.tag == "qwen2.5-coder:7b" && r.reason.contains("tool calling")));
}

#[test]
fn a_measured_size_replaces_the_estimate_and_an_installed_tag_is_reused() {
    let cat = shipped();
    let e = cat.iter().find(|e| e.tag == "qwen3-coder:30b").unwrap();
    let mut derived = installed("qwen3-coder:30b-64k", e);
    derived.configured_context = Some(65536);
    let models = vec![installed("qwen3-coder:30b", e), derived];
    let mut m = Measured::new();
    m.insert(("qwen3-coder:30b".into(), 65536), 25_411_736_042);
    let c = pick(&idle(128), &models, &[], &cat, &m, &PickOptions::default())
        .chosen
        .unwrap();
    assert!(c.measured);
    assert_eq!(gib(c.bytes), 23.7);
    assert_eq!(
        (c.run_tag.as_str(), c.run_tag_exists),
        ("qwen3-coder:30b-64k", true)
    );
    let c = pick(
        &idle(128),
        &models[..1],
        &[],
        &cat,
        &Measured::new(),
        &PickOptions::default(),
    )
    .chosen
    .unwrap();
    assert_eq!(
        (c.run_tag.as_str(), c.run_tag_exists, c.measured),
        ("local/qwen3-coder-30b:64k", false, false)
    );
    let named = PickOptions {
        tag_namespace: "overseer".into(),
        ..Default::default()
    };
    let c = pick(
        &idle(128),
        &models[..1],
        &[],
        &cat,
        &Measured::new(),
        &named,
    )
    .chosen
    .unwrap();
    assert_eq!(c.run_tag, "overseer/qwen3-coder-30b:64k");
}

#[test]
fn the_users_order_comes_first() {
    let cat = all_verified();
    let p = pick(
        &idle(128),
        &[],
        &[],
        &cat,
        &Measured::new(),
        &PickOptions {
            preferred: vec!["qwen2.5-coder:7b".into(), "qwen2.5-coder:32b".into()],
            ..downloads()
        },
    );
    let order: Vec<String> = p
        .chosen
        .iter()
        .chain(p.alternatives.iter())
        .map(line)
        .collect();
    assert_eq!(
        &order[..3],
        [
            "qwen2.5-coder:7b at 32k",
            "qwen2.5-coder:32b at 32k",
            "qwen3-coder:30b at 64k"
        ]
    );
}

#[test]
fn automatic_allowlist_excludes_every_unchecked_model() {
    let cat = all_verified();
    let only = "qwen2.5-coder:7b";
    let allowed = PickOptions {
        allowed: Some(BTreeSet::from([only.into()])),
        ..downloads()
    };
    let p = pick(&idle(128), &[], &[], &cat, &Measured::new(), &allowed);
    assert_eq!(p.chosen.as_ref().map(|c| c.tag.as_str()), Some(only));
    assert!(p.alternatives.is_empty());
    assert!(
        p.rejected.iter().all(|r| r.tag == only),
        "unchecked models are not automatic candidates: {:?}",
        p.rejected.iter().map(|r| &r.tag).collect::<Vec<_>>()
    );

    let none = PickOptions {
        allowed: Some(BTreeSet::new()),
        ..downloads()
    };
    let p = pick(&idle(128), &[], &[], &cat, &Measured::new(), &none);
    assert!(p.chosen.is_none() && p.alternatives.is_empty() && p.rejected.is_empty());
}

/// An installed model the catalogue does not list.
fn unlisted(tag: &str, size: u64, max_context: u64, geometry: Option<Geometry>) -> Model {
    Model {
        tag: tag.into(),
        base: tag.into(),
        size,
        family: None,
        parameter_size: None,
        parameters: None,
        quantization: None,
        max_context: Some(max_context),
        configured_context: None,
        capabilities: vec!["tools".into()],
        geometry,
    }
}

#[test]
fn a_candidate_is_listed_once_and_one_that_cannot_be_sized_says_why() {
    let cat = all_verified();
    let opts = PickOptions {
        preferred: vec!["qwen3-coder:30b".into()],
        allow_unverified: true,
        may_download: true,
        ..Default::default()
    };
    let shape = Geometry {
        kv_heads_per_layer: vec![4; 32],
        key_length: 128,
        value_length: 128,
    };
    let models = vec![
        unlisted("sizeless:1b", 0, 65536, Some(shape.clone())),
        unlisted("short:1b", GIB, 8192, Some(shape)),
        unlisted("shapeless:1b", GIB, 65536, None),
        unlisted("measured-once:1b", GIB, 65536, None),
    ];
    let mut measured = Measured::new();
    measured.insert(("measured-once:1b".into(), 65536), 500 * GIB);

    let p = pick(&idle(64), &models, &[], &cat, &measured, &opts);

    // The user's own tag is also in the catalogue: it is one candidate per runtime, not two.
    let mut listed: Vec<(&str, &str)> = Vec::new();
    for choice in p.chosen.iter().chain(&p.alternatives) {
        listed.push((&choice.tag, &choice.runtime));
    }
    for rejected in &p.rejected {
        listed.push((&rejected.tag, &rejected.runtime));
    }
    for runtime in ["ollama", "mlx"] {
        let times = listed
            .iter()
            .filter(|(tag, of)| *tag == "qwen3-coder:30b" && *of == runtime)
            .count();
        assert_eq!(times, 1, "{runtime}");
    }

    let why = |tag: &str| -> &str {
        let rejected = p.rejected.iter().find(|r| r.tag == tag).unwrap();
        &rejected.reason
    };
    assert_eq!(why("sizeless:1b"), "its size is unknown");
    assert_eq!(
        why("short:1b"),
        "its longest context (8192) is below the floor (16384)"
    );
    assert_eq!(
        why("shapeless:1b"),
        "its size cannot be estimated (no measurement and no geometry)"
    );
    // Measured at 64k only: below that its size is unknown, so the last known size is reported.
    assert_eq!(
        why("measured-once:1b"),
        format!(
            "too big: 500 GiB at a 64k context is over the budget of {} GiB",
            gib(p.budget.budget)
        )
    );
}

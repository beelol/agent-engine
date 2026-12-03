//! Setup the tests of the models share.

use agent_model_local::models::{
    catalogue, Choice, Entry, Geometry, Model, PickOptions, RuntimeModel,
};
use agent_model_local::sys::{Memory, Pressure, GIB};
use serde_json::json;
use std::path::Path;

/// A path with no file: the shipped catalogue alone, with no checks recorded on this machine.
const NO_LOCAL_CHECKS: &str = "";
const CATALOGUE: &str = include_str!("../fixtures/catalogue.json");

pub fn mem(total_gib: u64, available_gib: f64) -> Memory {
    Memory {
        total: total_gib * GIB,
        available: (available_gib * GIB as f64) as u64,
        pressure: Pressure::Normal,
        level: None,
        source: "test".into(),
    }
}

/// A machine with nothing else running: everything but 10% is available.
pub fn idle(total_gib: u64) -> Memory {
    mem(total_gib, total_gib as f64 * 0.9)
}

pub fn all_verified() -> Vec<Entry> {
    catalogue(CATALOGUE, Path::new(NO_LOCAL_CHECKS))
        .into_iter()
        .map(|mut e| {
            e.verified = json!({"opencode": {"status": "passed"}});
            e
        })
        .collect()
}

pub fn shipped() -> Vec<Entry> {
    catalogue(CATALOGUE, Path::new(NO_LOCAL_CHECKS))
}

pub fn installed(tag: &str, entry: &Entry) -> Model {
    Model {
        tag: tag.into(),
        base: entry.tag.clone(),
        size: entry.disk_bytes,
        family: None,
        parameter_size: None,
        parameters: entry.parameters,
        quantization: None,
        max_context: Some(entry.max_context),
        configured_context: None,
        capabilities: vec!["completion".into(), "tools".into()],
        geometry: entry.geometry.clone(),
    }
}

pub fn downloads() -> PickOptions {
    PickOptions {
        may_download: true,
        ..Default::default()
    }
}

pub fn line(c: &Choice) -> String {
    format!("{} at {}k", c.tag, c.context / 1024)
}

pub fn runtime_catalogue() -> Vec<Entry> {
    catalogue(
        &json!({"models": [{"tag": "qwen-test:7b", "tier": 1, "parameters": 7_000_000_000u64, "disk_bytes": 8 * GIB, "max_context": 65536, "geometry": {"block_count": 32, "head_count_kv": 4, "key_length": 128, "value_length": 128}, "verified": {"opencode": {"status": "passed"}}, "variants": [{"runtime": "mlx", "model": "qwen-test-7b-4bit", "quantization": "4bit", "disk_bytes": 4 * GIB, "max_context": 65536, "geometry": {"block_count": 32, "head_count_kv": 4, "key_length": 128, "value_length": 128}, "platforms": ["macos-arm64"], "verified": {"opencode": {"status": "passed", "note": "real edit and test passed"}}}]}]}).to_string(),
        Path::new(NO_LOCAL_CHECKS),
    )
}

pub fn mlx_model() -> RuntimeModel {
    RuntimeModel {
        runtime: "mlx".into(),
        model: "qwen-test-7b-4bit".into(),
        size: 4 * GIB,
        max_context: Some(65536),
        capabilities: vec!["tools".into()],
        geometry: Some(Geometry {
            kv_heads_per_layer: vec![4; 32],
            key_length: 128,
            value_length: 128,
        }),
    }
}

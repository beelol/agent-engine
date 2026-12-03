//! The catalogue of coding models: each model's size and shape, its runtime variants, and the
//! checks it passed with each harness.

use super::geometry::Geometry;
use super::json_fields::strings;
use super::pick::COMFORTABLE_CONTEXT;
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize, Clone, Debug)]
pub struct Entry {
    pub tag: String,
    pub tier: u64,
    pub parameters: Option<u64>,
    pub disk_bytes: u64,
    pub max_context: u64,
    pub geometry: Option<Geometry>,
    pub verified: Value,
    pub variants: Vec<RuntimeVariant>,
}

#[derive(Serialize, Clone, Debug)]
pub struct RuntimeVariant {
    pub runtime: String,
    pub model: String,
    pub source: Option<String>,
    pub revision: Option<String>,
    pub quantization: Option<String>,
    pub disk_bytes: u64,
    pub max_context: u64,
    pub geometry: Option<Geometry>,
    pub platforms: Vec<String>,
    pub verified: Value,
}

#[derive(Serialize, Clone, Debug)]
pub struct RuntimeModel {
    pub runtime: String,
    pub model: String,
    pub size: u64,
    pub max_context: Option<u64>,
    pub capabilities: Vec<String>,
    pub geometry: Option<Geometry>,
}

impl Entry {
    pub fn verified_with(&self, harness: &str) -> bool {
        passed(&self.verified, harness)
    }

    /// Why it is not verified, for the list of rejected candidates.
    pub fn verification_note(&self, harness: &str) -> String {
        verification_note(Some(&self.verified), harness)
    }

    fn from_catalogue(model: &Value) -> Option<Self> {
        let variants = items(&model["variants"])
            .filter_map(RuntimeVariant::from_catalogue)
            .collect();

        Some(Self {
            tag: model["tag"].as_str()?.to_string(),
            tier: model["tier"].as_u64().unwrap_or(9),
            parameters: model["parameters"].as_u64(),
            disk_bytes: model["disk_bytes"].as_u64()?,
            max_context: model["max_context"].as_u64().unwrap_or(COMFORTABLE_CONTEXT),
            geometry: Geometry::from_catalogue(&model["geometry"]),
            verified: model["verified"].clone(),
            variants,
        })
    }
}

impl RuntimeVariant {
    fn from_catalogue(variant: &Value) -> Option<Self> {
        Some(Self {
            runtime: variant["runtime"].as_str()?.to_string(),
            model: variant["model"].as_str()?.to_string(),
            source: variant["source"].as_str().map(str::to_string),
            revision: variant["revision"].as_str().map(str::to_string),
            quantization: variant["quantization"].as_str().map(str::to_string),
            disk_bytes: variant["disk_bytes"].as_u64()?,
            max_context: variant["max_context"]
                .as_u64()
                .unwrap_or(COMFORTABLE_CONTEXT),
            geometry: Geometry::from_catalogue(&variant["geometry"]),
            platforms: strings(&variant["platforms"]),
            verified: variant["verified"].clone(),
        })
    }
}

/// Whether the checks in `verified` (a catalogue entry's or a variant's) passed with `harness`.
pub(super) fn passed(verified: &Value, harness: &str) -> bool {
    verified[harness]["status"] == "passed"
}

/// Why a model with the checks in `verified` is not verified with `harness`.
pub(super) fn verification_note(verified: Option<&Value>, harness: &str) -> String {
    let Some(check) = verified.map(|checks| &checks[harness]) else {
        return format!("not verified with {harness}");
    };
    if check["status"] != "failed" {
        return format!("not verified with {harness}");
    }

    let note = check["note"].as_str().unwrap_or("no note");

    format!("failed its check with {harness}: {note}")
}

/// The elements of an array; none when `v` is not an array.
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn entries(v: &Value) -> Vec<Entry> {
    items(&v["models"])
        .filter_map(Entry::from_catalogue)
        .collect()
}

/// A catalogue (`shipped`, JSON text) with the checks recorded on this machine laid over it
/// (`local`: a file of the same shape, if it exists; its `verified` entries win and its new
/// entries are added).
pub fn catalogue(shipped: &str, local: &std::path::Path) -> Vec<Entry> {
    let shipped = serde_json::from_str(shipped).unwrap_or(Value::Null);
    let mut list = entries(&shipped);

    let Ok(local) = std::fs::read_to_string(local) else {
        return list;
    };
    let Ok(local) = serde_json::from_str::<Value>(&local) else {
        return list;
    };

    for recorded in entries(&local) {
        let Some(listed) = list.iter_mut().find(|entry| entry.tag == recorded.tag) else {
            list.push(recorded);
            continue;
        };

        let checks = listed.verified.as_object_mut();
        let recorded_checks = recorded.verified.as_object();
        if let (Some(checks), Some(recorded_checks)) = (checks, recorded_checks) {
            checks.extend(recorded_checks.clone());
        }
    }

    list
}

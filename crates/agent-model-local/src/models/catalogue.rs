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

    fn from_catalogue(m: &Value) -> Option<Self> {
        Some(Self {
            tag: m["tag"].as_str()?.to_string(),
            tier: m["tier"].as_u64().unwrap_or(9),
            parameters: m["parameters"].as_u64(),
            disk_bytes: m["disk_bytes"].as_u64()?,
            max_context: m["max_context"].as_u64().unwrap_or(COMFORTABLE_CONTEXT),
            geometry: Geometry::from_catalogue(&m["geometry"]),
            verified: m["verified"].clone(),
            variants: items(&m["variants"])
                .filter_map(RuntimeVariant::from_catalogue)
                .collect(),
        })
    }
}

impl RuntimeVariant {
    fn from_catalogue(v: &Value) -> Option<Self> {
        Some(Self {
            runtime: v["runtime"].as_str()?.to_string(),
            model: v["model"].as_str()?.to_string(),
            source: v["source"].as_str().map(str::to_string),
            revision: v["revision"].as_str().map(str::to_string),
            quantization: v["quantization"].as_str().map(str::to_string),
            disk_bytes: v["disk_bytes"].as_u64()?,
            max_context: v["max_context"].as_u64().unwrap_or(COMFORTABLE_CONTEXT),
            geometry: Geometry::from_catalogue(&v["geometry"]),
            platforms: strings(&v["platforms"]),
            verified: v["verified"].clone(),
        })
    }
}

/// Whether the checks in `verified` (a catalogue entry's or a variant's) passed with `harness`.
pub(super) fn passed(verified: &Value, harness: &str) -> bool {
    verified[harness]["status"] == "passed"
}

/// Why a model with the checks in `verified` is not verified with `harness`.
pub(super) fn verification_note(verified: Option<&Value>, harness: &str) -> String {
    let check = verified.map(|v| &v[harness]);
    match check.and_then(|c| c["status"].as_str()) {
        Some("failed") => format!(
            "failed its check with {harness}: {}",
            check.and_then(|c| c["note"].as_str()).unwrap_or("no note")
        ),
        _ => format!("not verified with {harness}"),
    }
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
    let mut list = entries(&serde_json::from_str(shipped).unwrap_or(Value::Null));
    if let Some(over) = std::fs::read_to_string(local)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        for o in entries(&over) {
            match list.iter_mut().find(|e| e.tag == o.tag) {
                Some(e) => {
                    if let (Some(into), Some(from)) =
                        (e.verified.as_object_mut(), o.verified.as_object())
                    {
                        into.extend(from.clone());
                    }
                }
                None => list.push(o),
            }
        }
    }
    list
}

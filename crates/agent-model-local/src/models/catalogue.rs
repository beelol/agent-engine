//! The catalogue of coding models: each model's size and shape, its runtime variants, and the
//! checks it passed with each harness.

use super::geometry::Geometry;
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
        self.verified[harness]["status"] == "passed"
    }

    /// Why it is not verified, for the list of rejected candidates.
    pub fn verification_note(&self, harness: &str) -> String {
        match self.verified[harness]["status"].as_str() {
            Some("failed") => format!(
                "failed its check with {harness}: {}",
                self.verified[harness]["note"].as_str().unwrap_or("no note")
            ),
            _ => format!("not verified with {harness}"),
        }
    }
}

fn entries(v: &Value) -> Vec<Entry> {
    v["models"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(Entry {
                        tag: m["tag"].as_str()?.to_string(),
                        tier: m["tier"].as_u64().unwrap_or(9),
                        parameters: m["parameters"].as_u64(),
                        disk_bytes: m["disk_bytes"].as_u64()?,
                        max_context: m["max_context"].as_u64().unwrap_or(COMFORTABLE_CONTEXT),
                        geometry: Geometry::from_catalogue(&m["geometry"]),
                        verified: m["verified"].clone(),
                        variants: m["variants"]
                            .as_array()
                            .map(|variants| {
                                variants
                                    .iter()
                                    .filter_map(|variant| {
                                        Some(RuntimeVariant {
                                            runtime: variant["runtime"].as_str()?.to_string(),
                                            model: variant["model"].as_str()?.to_string(),
                                            source: variant["source"].as_str().map(str::to_string),
                                            revision: variant["revision"]
                                                .as_str()
                                                .map(str::to_string),
                                            quantization: variant["quantization"]
                                                .as_str()
                                                .map(str::to_string),
                                            disk_bytes: variant["disk_bytes"].as_u64()?,
                                            max_context: variant["max_context"]
                                                .as_u64()
                                                .unwrap_or(COMFORTABLE_CONTEXT),
                                            geometry: Geometry::from_catalogue(
                                                &variant["geometry"],
                                            ),
                                            platforms: variant["platforms"]
                                                .as_array()
                                                .map(|values| {
                                                    values
                                                        .iter()
                                                        .filter_map(|value| {
                                                            value.as_str().map(str::to_string)
                                                        })
                                                        .collect()
                                                })
                                                .unwrap_or_default(),
                                            verified: variant["verified"].clone(),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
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

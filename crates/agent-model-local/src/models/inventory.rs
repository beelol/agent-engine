//! What this machine has: the Ollama program, whether it runs, its installed and loaded models,
//! and the free disk where it keeps them.

use super::geometry::Geometry;
use super::ollama_api::{get, post};
use crate::sys::Memory;
use anyhow::Result;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Serialize, Clone, Debug)]
pub struct Model {
    pub tag: String,
    /// The tag this one was derived from (its own when it is not derived); the catalogue's key.
    pub base: String,
    /// Bytes on disk.
    pub size: u64,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub parameters: Option<u64>,
    pub quantization: Option<String>,
    /// The longest context the model supports.
    pub max_context: Option<u64>,
    /// The context this tag is loaded with (`num_ctx` in its parameters), when it sets one.
    pub configured_context: Option<u64>,
    pub capabilities: Vec<String>,
    pub geometry: Option<Geometry>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Loaded {
    pub tag: String,
    /// Bytes in memory, as Ollama measures them.
    pub size: u64,
    pub size_vram: Option<u64>,
    pub context: Option<u64>,
    pub expires_at: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Ollama {
    /// Where the program was found, if it was.
    pub installed: Option<String>,
    pub version: Option<String>,
    pub running: bool,
    pub url: String,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Inventory {
    pub memory: Option<Memory>,
    pub memory_error: Option<String>,
    pub ollama: Ollama,
    pub models: Vec<Model>,
    pub loaded: Vec<Loaded>,
    pub models_dir: String,
    /// Free bytes where Ollama keeps its models.
    pub disk_free: Option<u64>,
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// `num_ctx` from the parameters text of `/api/show`.
pub fn configured_context(parameters: &str) -> Option<u64> {
    parameters
        .lines()
        .find_map(|l| l.trim().strip_prefix("num_ctx"))
        .and_then(|v| v.trim().parse().ok())
}

pub fn model_from(tag_entry: &Value, show: &Value) -> Model {
    let details = &tag_entry["details"];
    let tag = tag_entry["name"].as_str().unwrap_or_default().to_string();
    let info = &show["model_info"];
    let arch = info["general.architecture"].as_str().unwrap_or_default();
    let capabilities = if show["capabilities"].is_array() {
        strings(&show["capabilities"])
    } else {
        strings(&tag_entry["capabilities"])
    };
    Model {
        base: text(&details["parent_model"])
            .or_else(|| text(&show["details"]["parent_model"]))
            .unwrap_or_else(|| tag.clone()),
        size: tag_entry["size"].as_u64().unwrap_or(0),
        family: text(&details["family"]),
        parameter_size: text(&details["parameter_size"]),
        parameters: info["general.parameter_count"].as_u64(),
        quantization: text(&details["quantization_level"]),
        max_context: info[format!("{arch}.context_length")]
            .as_u64()
            .or_else(|| details["context_length"].as_u64()),
        configured_context: show["parameters"].as_str().and_then(configured_context),
        capabilities,
        geometry: Geometry::from_model_info(info),
        tag,
    }
}

/// Where the Ollama program usually is: the macOS app, Homebrew and system folders, then `PATH`.
pub fn program_candidates() -> Vec<PathBuf> {
    let mut c: Vec<PathBuf> = vec![
        "/Applications/Ollama.app/Contents/Resources/ollama".into(),
        "/usr/local/bin/ollama".into(),
        "/opt/homebrew/bin/ollama".into(),
        "/usr/bin/ollama".into(),
    ];
    c.extend(
        std::env::var("PATH")
            .unwrap_or_default()
            .split(':')
            .filter(|s| !s.is_empty())
            .map(|d| PathBuf::from(d).join("ollama")),
    );
    c
}

/// The first of `candidates` that is a file.
pub fn find_program(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|p| p.is_file())
}

pub fn models_dir() -> PathBuf {
    std::env::var_os("OLLAMA_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".ollama/models")
        })
}

/// Whether Ollama is installed (`program`, found by the caller) and answers at `url` (the result
/// of [`check_url`](super::check_url); a refused address is reported as such and never called).
pub fn ollama_status(url: Result<String>, program: Option<PathBuf>) -> Ollama {
    let (url, running) = match url {
        Ok(url) => {
            let running = get(&url, "/api/version", 3);
            (url, running)
        }
        Err(e) => (format!("refused: {e}"), Err(e)),
    };
    let version = running.as_ref().ok().and_then(|v| text(&v["version"]));
    let detail = match (&program, &running) {
        (_, Ok(_)) => "Ollama is running".to_string(),
        (Some(_), Err(e)) => format!("Ollama is installed but not running ({e})"),
        (None, Err(_)) => "Ollama is not installed".to_string(),
    };
    Ollama {
        installed: program.map(|p| p.display().to_string()),
        version,
        running: running.is_ok(),
        url,
        detail,
    }
}

pub fn loaded(url: &str) -> Result<Vec<Loaded>> {
    let ps = get(url, "/api/ps", 5)?;
    Ok(ps["models"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|m| Loaded {
                    tag: m["name"].as_str().unwrap_or_default().to_string(),
                    size: m["size"].as_u64().unwrap_or(0),
                    size_vram: m["size_vram"].as_u64(),
                    context: m["context_length"].as_u64(),
                    expires_at: text(&m["expires_at"]),
                })
                .collect()
        })
        .unwrap_or_default())
}

pub fn installed_models(url: &str) -> Result<Vec<Model>> {
    let tags = get(url, "/api/tags", 10)?;
    let list = tags["models"].as_array().cloned().unwrap_or_default();
    Ok(list
        .iter()
        .map(|entry| {
            let show =
                post(url, "/api/show", &json!({"model": entry["name"]}), 10).unwrap_or(Value::Null);
            model_from(entry, &show)
        })
        .collect())
}

/// What this machine has: `memory` as read, Ollama's status at `url` (with the `program` found)
/// and, when it runs, its models, and the free disk (`disk_free`) where it keeps them.
pub fn inventory(
    memory: Result<Memory>,
    url: Result<String>,
    program: Option<PathBuf>,
    disk_free: impl FnOnce(&std::path::Path) -> Option<u64>,
) -> Inventory {
    let (memory, memory_error) = match memory {
        Ok(m) => (Some(m), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let ollama = ollama_status(url, program);
    let (models, loaded) = if ollama.running {
        (
            installed_models(&ollama.url).unwrap_or_default(),
            loaded(&ollama.url).unwrap_or_default(),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let dir = models_dir();
    Inventory {
        memory,
        memory_error,
        ollama,
        models,
        loaded,
        disk_free: disk_free(&dir),
        models_dir: dir.display().to_string(),
    }
}

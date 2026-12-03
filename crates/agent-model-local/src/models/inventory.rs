//! What this machine has: the Ollama program, whether it runs, its installed and loaded models,
//! and the free disk where it keeps them.

use super::geometry::Geometry;
use super::json_fields::{strings, text};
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

/// `num_ctx` from the parameters text of `/api/show`.
pub fn configured_context(parameters: &str) -> Option<u64> {
    for line in parameters.lines() {
        if let Some(value) = line.trim().strip_prefix("num_ctx") {
            return value.trim().parse().ok();
        }
    }

    None
}

pub fn model_from(tag_entry: &Value, show: &Value) -> Model {
    let details = &tag_entry["details"];
    let info = &show["model_info"];
    let tag = tag_entry["name"].as_str().unwrap_or_default().to_string();

    // A derived tag names the model it was made from; any other tag is its own base.
    let listed_parent = text(&details["parent_model"]);
    let shown_parent = text(&show["details"]["parent_model"]);
    let base = listed_parent
        .or(shown_parent)
        .unwrap_or_else(|| tag.clone());

    // What `/api/show` says comes first; the list is used for what it leaves out.
    let capabilities = if show["capabilities"].is_array() {
        strings(&show["capabilities"])
    } else {
        strings(&tag_entry["capabilities"])
    };

    let architecture = info["general.architecture"].as_str().unwrap_or_default();
    let shown_context = info[format!("{architecture}.context_length")].as_u64();
    let listed_context = details["context_length"].as_u64();
    let max_context = shown_context.or(listed_context);

    let configured_context = show["parameters"].as_str().and_then(configured_context);

    Model {
        tag,
        base,
        size: tag_entry["size"].as_u64().unwrap_or(0),
        family: text(&details["family"]),
        parameter_size: text(&details["parameter_size"]),
        parameters: info["general.parameter_count"].as_u64(),
        quantization: text(&details["quantization_level"]),
        max_context,
        configured_context,
        capabilities,
        geometry: Geometry::from_model_info(info),
    }
}

/// Where the Ollama program usually is: the macOS app, Homebrew and system folders, then `PATH`.
pub fn program_candidates() -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = vec![
        "/Applications/Ollama.app/Contents/Resources/ollama".into(),
        "/usr/local/bin/ollama".into(),
        "/opt/homebrew/bin/ollama".into(),
        "/usr/bin/ollama".into(),
    ];

    let path = std::env::var("PATH").unwrap_or_default();
    for folder in path.split(':') {
        if !folder.is_empty() {
            candidates.push(PathBuf::from(folder).join("ollama"));
        }
    }

    candidates
}

/// The first of `candidates` that is a file.
pub fn find_program(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|candidate| candidate.is_file())
}

pub fn models_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OLLAMA_MODELS") {
        return PathBuf::from(dir);
    }

    let home = std::env::var("HOME").unwrap_or_default();

    PathBuf::from(home).join(".ollama/models")
}

/// Whether Ollama is installed (`program`, found by the caller) and answers at `url` (the result
/// of [`check_url`](super::check_url); a refused address is reported as such and never called).
pub fn ollama_status(url: Result<String>, program: Option<PathBuf>) -> Ollama {
    let (url, answer) = match url {
        Ok(url) => {
            let answer = get(&url, "/api/version", 3);
            (url, answer)
        }
        Err(refusal) => (format!("refused: {refusal}"), Err(refusal)),
    };

    let version = match &answer {
        Ok(answer) => text(&answer["version"]),
        Err(_) => None,
    };
    let detail = match (&program, &answer) {
        (_, Ok(_)) => "Ollama is running".to_string(),
        (Some(_), Err(error)) => format!("Ollama is installed but not running ({error})"),
        (None, Err(_)) => "Ollama is not installed".to_string(),
    };
    let installed = program.map(|path| path.display().to_string());

    Ollama {
        installed,
        version,
        running: answer.is_ok(),
        url,
        detail,
    }
}

pub fn loaded(url: &str) -> Result<Vec<Loaded>> {
    let answer = get(url, "/api/ps", 5)?;
    let Some(running) = answer["models"].as_array() else {
        return Ok(Vec::new());
    };

    let mut loaded = Vec::new();
    for model in running {
        loaded.push(Loaded {
            tag: model["name"].as_str().unwrap_or_default().to_string(),
            size: model["size"].as_u64().unwrap_or(0),
            size_vram: model["size_vram"].as_u64(),
            context: model["context_length"].as_u64(),
            expires_at: text(&model["expires_at"]),
        });
    }

    Ok(loaded)
}

pub fn installed_models(url: &str) -> Result<Vec<Model>> {
    let answer = get(url, "/api/tags", 10)?;
    let Some(listed) = answer["models"].as_array() else {
        return Ok(Vec::new());
    };

    let mut models = Vec::new();
    for entry in listed {
        // A model `/api/show` does not answer for is kept with what the list says about it.
        let request = json!({"model": entry["name"]});
        let show = post(url, "/api/show", &request, 10).unwrap_or(Value::Null);

        models.push(model_from(entry, &show));
    }

    Ok(models)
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
        Ok(memory) => (Some(memory), None),
        Err(error) => (None, Some(error.to_string())),
    };

    let ollama = ollama_status(url, program);
    let mut models = Vec::new();
    let mut loaded_now = Vec::new();
    if ollama.running {
        models = installed_models(&ollama.url).unwrap_or_default();
        loaded_now = loaded(&ollama.url).unwrap_or_default();
    }

    let dir = models_dir();
    let disk_free = disk_free(&dir);

    Inventory {
        memory,
        memory_error,
        ollama,
        models,
        loaded: loaded_now,
        models_dir: dir.display().to_string(),
        disk_free,
    }
}

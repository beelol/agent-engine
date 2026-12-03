//! The guard every load goes through, and a load that watches memory and stops when it runs short.

use super::budget::{budget, estimate};
use super::catalogue::Entry;
use super::inventory::{Loaded, Model};
use super::measured_sizes::Measured;
use super::ollama_api::post;
use super::pick::derived_tag;
use super::pick_options::PickOptions;
use crate::sys::{gib, Memory, Pressure};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// May this model be loaded at this context right now, with `mem` a fresh memory reading and
/// `loaded` Ollama's own list of loaded models, never an earlier pick? Every path that loads a
/// model asks here first, and there is no override.
#[allow(clippy::too_many_arguments)]
pub fn approve_with(
    mem: &Memory,
    tag: &str,
    context: u64,
    models: &[Model],
    loaded: &[Loaded],
    catalogue: &[Entry],
    measured: &Measured,
    opts: &PickOptions,
) -> Result<Value> {
    let model = models.iter().find(|m| m.tag == tag);
    let base = model
        .map(|m| m.base.clone())
        .unwrap_or_else(|| tag.to_string());
    let entry = catalogue.iter().find(|e| e.tag == base);
    let weights = model.map(|m| m.size).filter(|s| *s > 0).or(entry.map(|e| e.disk_bytes)).ok_or_else(|| anyhow!("{tag} is not installed and not in the catalogue; its size is unknown, so it is not loaded"))?;
    let geometry = model
        .and_then(|m| m.geometry.clone())
        .or_else(|| entry.and_then(|e| e.geometry.clone()));
    let known = measured.get(&(base.clone(), context)).copied();
    let bytes = known
        .or_else(|| estimate(weights, geometry.as_ref(), context))
        .ok_or_else(|| anyhow!("the size of {tag} cannot be estimated, so it is not loaded"))?;
    // A copy of this model that is already loaded at this context or more, under this tag or any
    // other tag of the same base, costs nothing to use again.
    let same_base = |l: &Loaded| {
        l.tag == tag || l.tag == base || models.iter().any(|m| m.tag == l.tag && m.base == base)
    };
    let held = loaded
        .iter()
        .filter(|l| same_base(l) && l.context.unwrap_or(0) >= context)
        .map(|l| l.size)
        .max()
        .unwrap_or(0);
    let b = budget(mem, opts, held);
    // Another model that is loaded stays loaded: the two together must fit the share.
    let beside: Vec<&Loaded> = loaded.iter().filter(|l| !same_base(l)).collect();
    let others: u64 = beside.iter().map(|l| l.size).sum();
    if held == 0 && others > 0 && bytes + others > b.ceiling_share {
        bail!("{tag} does not fit beside {}: {} GiB and {} GiB together are over {}% of {} GiB ({} GiB)", beside.iter().map(|l| l.tag.as_str()).collect::<Vec<_>>().join(" and "), gib(bytes), gib(others), b.ceiling_percent, gib(b.total), gib(b.ceiling_share));
    }
    if bytes > b.budget {
        bail!("{tag} is too big to load: {} GiB at a {}k context is over the budget of {} GiB ({}% of {} GiB is {} GiB; {} GiB available minus {} GiB headroom is {} GiB{}){}", gib(bytes), context / 1024, gib(b.budget), b.ceiling_percent, gib(b.total), gib(b.ceiling_share), gib(b.available + held), gib(b.headroom), gib(b.ceiling_now), match (b.level, b.ceiling_level) {
            (Some(level), Some(left)) => format!("; the system counts {level}% of memory as free and {}% is kept free, which leaves {} GiB", b.level_floor, gib(left)),
            _ => String::new(),
        }, b.note.as_ref().map(|n| format!("; {n}")).unwrap_or_default());
    }
    Ok(
        json!({"tag": tag, "base": base, "context": context, "bytes": bytes, "measured": known.is_some(), "already_loaded": held > 0, "budget": b}),
    )
}

/// The tag to run `base` at `context`: `tag` itself or another installed tag when it already sets
/// that context, otherwise the derived tag in `namespace`, created in Ollama at `url` from the base
/// (it shares the weights, so it takes no disk and is made at once).
pub fn ensure_tag(
    url: &str,
    namespace: &str,
    models: &[Model],
    tag: &str,
    base: &str,
    context: u64,
) -> Result<String> {
    if let Some(m) = models
        .iter()
        .find(|m| m.tag == tag && m.configured_context == Some(context))
    {
        return Ok(m.tag.clone());
    }
    if let Some(m) = models
        .iter()
        .find(|m| m.base == base && m.configured_context == Some(context))
    {
        return Ok(m.tag.clone());
    }
    if !models.iter().any(|m| m.tag == base || m.tag == tag) {
        bail!("{base} is not installed");
    }
    let from = if models.iter().any(|m| m.tag == base) {
        base
    } else {
        tag
    };
    let name = derived_tag(namespace, base, context);
    let answer = post(
        url,
        "/api/create",
        &json!({"model": name, "from": from, "parameters": {"num_ctx": context}, "stream": false}),
        120,
    )?;
    if answer["status"] != "success" {
        bail!("Ollama did not create {name}: {answer}");
    }
    Ok(name)
}

/// Unloads a model (`keep_alive: 0`).
pub fn unload(url: &str, tag: &str) -> Result<()> {
    post(
        url,
        "/api/generate",
        &json!({"model": tag, "keep_alive": 0}),
        30,
    )
    .map(|_| ())
}

/// Should a load in progress be stopped? Available memory under half the headroom, or the
/// system's critical pressure.
pub fn must_stop_load(mem: &Memory, headroom: u64) -> Option<String> {
    if mem.pressure == Pressure::Critical {
        return Some("the system reports critical memory pressure".into());
    }
    (mem.available < headroom / 2).then(|| {
        format!(
            "available memory fell to {} GiB, under half the headroom of {} GiB",
            gib(mem.available),
            gib(headroom)
        )
    })
}

/// Loads an approved model in Ollama at `url` while watching memory: `memory` is read every
/// `every`, and `sampled` is told each reading and its number. If memory runs short the load is
/// cancelled, the model unloaded, and the reason returned as the error.
#[allow(clippy::too_many_arguments)]
pub fn load_guarded(
    url: &str,
    tag: &str,
    context: u64,
    headroom: u64,
    keep_alive: &str,
    every: Duration,
    mut memory: impl FnMut() -> Result<Memory>,
    mut sampled: impl FnMut(&Memory, u64) -> Result<()>,
) -> Result<Value> {
    let (tx, rx) = std::sync::mpsc::channel();
    let body = json!({"model": tag, "prompt": "", "keep_alive": keep_alive, "options": {"num_ctx": context}});
    let at = url.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(post(&at, "/api/generate", &body, 600));
    });
    let started = std::time::Instant::now();
    let mut samples = 0u64;
    let mut lowest = u64::MAX;
    loop {
        match rx.recv_timeout(every) {
            Ok(result) => {
                result?;
                return Ok(
                    json!({"tag": tag, "context": context, "load_ms": started.elapsed().as_millis() as u64, "samples": samples, "lowest_available": if lowest == u64::MAX { Value::Null } else { json!(lowest) }}),
                );
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                let mem = memory()?;
                samples += 1;
                lowest = lowest.min(mem.available);
                sampled(&mem, samples)?;
                if let Some(why) = must_stop_load(&mem, headroom) {
                    let _ = unload(url, tag);
                    bail!("the load of {tag} was cancelled and the model unloaded: {why}");
                }
            }
            Err(_) => bail!("the load of {tag} ended without an answer"),
        }
    }
}

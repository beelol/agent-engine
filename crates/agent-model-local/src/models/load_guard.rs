//! The guard every load goes through, and a load that watches memory and stops when it runs short.

use super::budget::{budget, estimate};
use super::catalogue::Entry;
use super::inventory::{Loaded, Model};
use super::measured_sizes::Measured;
use super::ollama_api::post;
use super::pick::derived_tag;
use super::pick_options::PickOptions;
use crate::sys::{gib, Memory, Pressure};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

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
    let model = models.iter().find(|model| model.tag == tag);
    let base = match model {
        Some(model) => model.base.clone(),
        None => tag.to_string(),
    };
    let entry = catalogue.iter().find(|entry| entry.tag == base);

    let installed_size = model.map(|model| model.size).filter(|size| *size > 0);
    let listed_size = entry.map(|entry| entry.disk_bytes);
    let Some(weights) = installed_size.or(listed_size) else {
        bail!("{tag} is not installed and not in the catalogue; its size is unknown, so it is not loaded");
    };

    let installed_geometry = model.and_then(|model| model.geometry.clone());
    let listed_geometry = entry.and_then(|entry| entry.geometry.clone());
    let geometry = installed_geometry.or(listed_geometry);

    let known = measured.get(&(base.clone(), context)).copied();
    let estimated = estimate(weights, geometry.as_ref(), context);
    let Some(bytes) = known.or(estimated) else {
        bail!("the size of {tag} cannot be estimated, so it is not loaded");
    };

    // A copy of this model that is already loaded at this context or more, under this tag or any
    // other tag of the same base, costs nothing to use again. Every other loaded model stays
    // loaded beside it.
    let mut held = 0;
    let mut beside: Vec<&Loaded> = Vec::new();
    for copy in loaded {
        let is_tag_of_base = models
            .iter()
            .any(|model| model.tag == copy.tag && model.base == base);
        let is_this_model = copy.tag == tag || copy.tag == base || is_tag_of_base;

        if !is_this_model {
            beside.push(copy);
        } else if copy.context.unwrap_or(0) >= context {
            held = held.max(copy.size);
        }
    }

    let budget = budget(mem, opts, held);

    // Another model that is loaded stays loaded: the two together must fit the share.
    let others: u64 = beside.iter().map(|other| other.size).sum();
    if held == 0 && others > 0 && bytes + others > budget.ceiling_share {
        let names: Vec<&str> = beside.iter().map(|other| other.tag.as_str()).collect();
        let beside = names.join(" and ");
        let together = format!("{} GiB and {} GiB together", gib(bytes), gib(others));
        let share = format!(
            "{}% of {} GiB ({} GiB)",
            budget.ceiling_percent,
            gib(budget.total),
            gib(budget.ceiling_share)
        );

        bail!("{tag} does not fit beside {beside}: {together} are over {share}");
    }

    if bytes > budget.budget {
        let needs = format!("{} GiB at a {}k context", gib(bytes), context / 1024);
        let limit = format!("the budget of {} GiB", gib(budget.budget));
        let share = format!(
            "{}% of {} GiB is {} GiB",
            budget.ceiling_percent,
            gib(budget.total),
            gib(budget.ceiling_share)
        );
        let now = format!(
            "{} GiB available minus {} GiB headroom is {} GiB",
            gib(budget.available + held),
            gib(budget.headroom),
            gib(budget.ceiling_now)
        );
        let system_level = match (budget.level, budget.ceiling_level) {
            (Some(level), Some(left)) => format!(
                "; the system counts {level}% of memory as free and {}% is kept free, which leaves {} GiB",
                budget.level_floor,
                gib(left)
            ),
            _ => String::new(),
        };
        let note = match &budget.note {
            Some(note) => format!("; {note}"),
            None => String::new(),
        };

        bail!(
            "{tag} is too big to load: {needs} is over {limit} ({share}; {now}{system_level}){note}"
        );
    }

    Ok(json!({
        "tag": tag,
        "base": base,
        "context": context,
        "bytes": bytes,
        "measured": known.is_some(),
        "already_loaded": held > 0,
        "budget": budget,
    }))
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
    let this_tag = models
        .iter()
        .find(|model| model.tag == tag && model.configured_context == Some(context));
    if let Some(model) = this_tag {
        return Ok(model.tag.clone());
    }

    let tag_of_base = models
        .iter()
        .find(|model| model.base == base && model.configured_context == Some(context));
    if let Some(model) = tag_of_base {
        return Ok(model.tag.clone());
    }

    let base_is_installed = models.iter().any(|model| model.tag == base);
    let tag_is_installed = models.iter().any(|model| model.tag == tag);
    if !base_is_installed && !tag_is_installed {
        bail!("{base} is not installed");
    }

    let from = if base_is_installed { base } else { tag };
    let name = derived_tag(namespace, base, context);
    let request = json!({
        "model": name,
        "from": from,
        "parameters": {"num_ctx": context},
        "stream": false,
    });

    let answer = post(url, "/api/create", &request, 120)?;
    if answer["status"] != "success" {
        bail!("Ollama did not create {name}: {answer}");
    }

    Ok(name)
}

/// Unloads a model (`keep_alive: 0`).
pub fn unload(url: &str, tag: &str) -> Result<()> {
    let request = json!({"model": tag, "keep_alive": 0});
    post(url, "/api/generate", &request, 30)?;

    Ok(())
}

/// Should a load in progress be stopped? Available memory under half the headroom, or the
/// system's critical pressure.
pub fn must_stop_load(mem: &Memory, headroom: u64) -> Option<String> {
    if mem.pressure == Pressure::Critical {
        return Some("the system reports critical memory pressure".into());
    }

    if mem.available >= headroom / 2 {
        return None;
    }

    Some(format!(
        "available memory fell to {} GiB, under half the headroom of {} GiB",
        gib(mem.available),
        gib(headroom)
    ))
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
    let request = json!({
        "model": tag,
        "prompt": "",
        "keep_alive": keep_alive,
        "options": {"num_ctx": context},
    });

    // The load runs on its own thread, so that memory can be sampled while Ollama works.
    let (send_answer, answer) = channel();
    let address = url.to_string();
    std::thread::spawn(move || {
        let _ = send_answer.send(post(&address, "/api/generate", &request, 600));
    });

    let started = Instant::now();
    let mut samples = 0u64;
    let mut lowest = u64::MAX;

    loop {
        match answer.recv_timeout(every) {
            Ok(result) => {
                result?;

                let lowest_available = if lowest == u64::MAX {
                    Value::Null
                } else {
                    json!(lowest)
                };

                return Ok(json!({
                    "tag": tag,
                    "context": context,
                    "load_ms": started.elapsed().as_millis() as u64,
                    "samples": samples,
                    "lowest_available": lowest_available,
                }));
            }
            Err(RecvTimeoutError::Timeout) => {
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

//! The pick: the best local model that fits the budget, and why every other candidate was not
//! taken.

use super::budget::{budget, estimate, Budget};
use super::catalogue::{Entry, RuntimeModel, RuntimeVariant};
use super::geometry::Geometry;
use super::inventory::{Loaded, Model};
use super::measured_sizes::Measured;
use super::pick_options::PickOptions;
use crate::sys::{gib, Memory};
use serde::Serialize;

/// A model that only fits below this context is considered after every model that fits at it.
pub const COMFORTABLE_CONTEXT: u64 = 32768;

#[derive(Serialize, Clone, Debug)]
pub struct Choice {
    /// The catalogue's tag (the base model).
    pub tag: String,
    /// The tag to run: an installed one that already sets this context, or the derived tag
    /// created for it ([`derived_tag`], which shares the weights and takes no disk).
    pub run_tag: String,
    pub run_tag_exists: bool,
    pub context: u64,
    pub bytes: u64,
    /// True when `bytes` is Ollama's own measurement, false when it is the estimate.
    pub measured: bool,
    pub tier: u64,
    pub installed: bool,
    /// Bytes to download first, when the model is not installed.
    pub download_bytes: Option<u64>,
    pub verified: bool,
    pub runtime: String,
    pub model: String,
    pub rationale: String,
    pub budget: Budget,
}

#[derive(Serialize, Clone, Debug)]
pub struct Rejected {
    pub tag: String,
    pub runtime: String,
    pub reason: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Pick {
    pub chosen: Option<Choice>,
    /// Every other candidate that fits, in the order it would be taken.
    pub alternatives: Vec<Choice>,
    pub rejected: Vec<Rejected>,
    pub budget: Budget,
}

/// The name of the tag created for `base` at `context`, in `namespace`. The context is the tag
/// itself, so that Ollama keeps the name as it is (a name without a tag becomes `<name>:latest`).
pub fn derived_tag(namespace: &str, base: &str, context: u64) -> String {
    format!(
        "{namespace}/{}:{}k",
        base.replace([':', '/'], "-"),
        context / 1024
    )
}

/// A model's name as Ollama lists it: a name without a tag means `latest`.
pub fn canonical(tag: &str) -> String {
    match tag.rsplit('/').next() {
        Some(last) if !last.contains(':') => format!("{tag}:latest"),
        _ => tag.to_string(),
    }
}

/// The contexts tried for a model: the target (or the model's own maximum when that is smaller),
/// then half of it, down to the floor.
pub fn context_steps(target: u64, floor: u64, max: u64) -> Vec<u64> {
    let mut steps = Vec::new();
    let mut c = target.min(max);
    while c >= floor && c > 0 {
        steps.push(c);
        c /= 2;
    }
    steps
}

struct Candidate {
    tag: String,
    runtime: String,
    model: String,
    runtime_order: u64,
    platforms: Vec<String>,
    tier: u64,
    /// Smaller comes first within a tier.
    order: u64,
    weights: u64,
    max_context: u64,
    geometry: Option<Geometry>,
    installed: Vec<Model>,
    runtime_model: Option<RuntimeModel>,
    verified: bool,
    note: String,
    tools: bool,
}

/// The best local model that fits, and why every other candidate was not taken. Pure: everything
/// it decides from is passed in, so it can be tested for any machine.
pub fn pick(
    mem: &Memory,
    models: &[Model],
    loaded: &[Loaded],
    catalogue: &[Entry],
    measured: &Measured,
    opts: &PickOptions,
) -> Pick {
    pick_with_runtimes(
        mem,
        models,
        loaded,
        &[],
        catalogue,
        measured,
        opts,
        &platform_key(),
    )
}

pub fn platform_key() -> String {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64".into()
    } else {
        format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn pick_with_runtimes(
    mem: &Memory,
    models: &[Model],
    loaded: &[Loaded],
    runtime_models: &[RuntimeModel],
    catalogue: &[Entry],
    measured: &Measured,
    opts: &PickOptions,
    platform: &str,
) -> Pick {
    let base_budget = budget(mem, opts, 0);
    let mut candidates: Vec<Candidate> = Vec::new();
    let installed_as = |tag: &str| -> Vec<Model> {
        models
            .iter()
            .filter(|m| m.base == tag || m.tag == tag)
            .cloned()
            .collect()
    };
    // `order` keeps the user's own order within tier 0; elsewhere the larger model comes first.
    let add = |candidates: &mut Vec<Candidate>,
               tag: &str,
               tier: u64,
               entry: Option<&Entry>,
               variant: Option<&RuntimeVariant>,
               order: Option<u64>,
               runtime_order: u64| {
        if opts
            .allowed
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(tag))
        {
            return;
        }
        let runtime = variant.map(|v| v.runtime.as_str()).unwrap_or("ollama");
        let model = variant.map(|v| v.model.as_str()).unwrap_or(tag);
        if candidates
            .iter()
            .any(|c| c.tag == tag && c.runtime == runtime && c.model == model)
        {
            return;
        }
        let installed = if runtime == "ollama" {
            installed_as(tag)
        } else {
            Vec::new()
        };
        let runtime_model = runtime_models
            .iter()
            .find(|m| m.runtime == runtime && m.model == model)
            .cloned();
        let first = installed
            .iter()
            .find(|m| m.tag == tag)
            .or(installed.first());
        if entry.is_none() && first.is_none() && runtime_model.is_none() {
            return;
        }
        let verified = variant
            .map(|v| &v.verified)
            .or_else(|| entry.map(|e| &e.verified));
        candidates.push(Candidate {
            tag: tag.to_string(),
            runtime: runtime.to_string(),
            model: model.to_string(),
            runtime_order,
            platforms: variant.map(|v| v.platforms.clone()).unwrap_or_default(),
            tier,
            order: order.unwrap_or_else(|| {
                u64::MAX
                    - first
                        .and_then(|m| m.parameters)
                        .or(entry.and_then(|e| e.parameters))
                        .unwrap_or(0)
            }),
            weights: runtime_model
                .as_ref()
                .map(|m| m.size)
                .filter(|s| *s > 0)
                .or_else(|| first.map(|m| m.size).filter(|s| *s > 0))
                .or_else(|| variant.map(|v| v.disk_bytes))
                .or(entry.map(|e| e.disk_bytes))
                .unwrap_or(0),
            max_context: runtime_model
                .as_ref()
                .and_then(|m| m.max_context)
                .or_else(|| first.and_then(|m| m.max_context))
                .or_else(|| variant.map(|v| v.max_context))
                .or(entry.map(|e| e.max_context))
                .unwrap_or(COMFORTABLE_CONTEXT),
            geometry: runtime_model
                .as_ref()
                .and_then(|m| m.geometry.clone())
                .or_else(|| first.and_then(|m| m.geometry.clone()))
                .or_else(|| variant.and_then(|v| v.geometry.clone()))
                .or_else(|| entry.and_then(|e| e.geometry.clone())),
            tools: runtime_model
                .as_ref()
                .map(|m| m.capabilities.iter().any(|c| c == "tools"))
                .or_else(|| first.map(|m| m.capabilities.iter().any(|c| c == "tools")))
                .unwrap_or(true),
            verified: verified.is_some_and(|v| v[&opts.harness]["status"] == "passed"),
            note: match verified.and_then(|v| v[&opts.harness]["status"].as_str()) {
                Some("failed") => format!(
                    "failed its check with {}: {}",
                    opts.harness,
                    verified.unwrap()[&opts.harness]["note"]
                        .as_str()
                        .unwrap_or("no note")
                ),
                _ => format!("not verified with {}", opts.harness),
            },
            installed,
            runtime_model,
        });
    };
    for (i, tag) in opts.preferred.iter().enumerate() {
        let entry = catalogue.iter().find(|e| &e.tag == tag);
        add(&mut candidates, tag, 0, entry, None, Some(i as u64), 0);
        if let Some(entry) = entry {
            for (n, variant) in entry.variants.iter().enumerate() {
                add(
                    &mut candidates,
                    tag,
                    0,
                    Some(entry),
                    Some(variant),
                    Some(i as u64),
                    n as u64 + 1,
                );
            }
        }
    }
    for e in catalogue {
        add(&mut candidates, &e.tag, e.tier, Some(e), None, None, 0);
        for (n, variant) in e.variants.iter().enumerate() {
            add(
                &mut candidates,
                &e.tag,
                e.tier,
                Some(e),
                Some(variant),
                None,
                n as u64 + 1,
            );
        }
    }
    if opts.allow_unverified {
        for m in models {
            add(&mut candidates, &m.base, 5, None, None, None, 0);
        }
    }

    let mut fits: Vec<(u64, Choice)> = Vec::new();
    let mut rejected: Vec<Rejected> = Vec::new();
    for c in candidates {
        let reject = |reason: String, rejected: &mut Vec<Rejected>| {
            rejected.push(Rejected {
                tag: c.tag.clone(),
                runtime: c.runtime.clone(),
                reason,
            })
        };
        if c.runtime == "mlx" && opts.harness != "opencode" {
            reject(
                "MLX runs through OpenCode; select the OpenCode local harness".into(),
                &mut rejected,
            );
            continue;
        }
        if !c.platforms.is_empty() && !c.platforms.iter().any(|supported| supported == platform) {
            reject(
                format!(
                    "{} requires {} (this machine is {platform})",
                    c.runtime,
                    c.platforms.join(" or ")
                ),
                &mut rejected,
            );
            continue;
        }
        if !c.tools {
            reject(
                "Ollama does not report tool calling for it".into(),
                &mut rejected,
            );
            continue;
        }
        if !c.verified && !opts.allow_unverified {
            reject(c.note.clone(), &mut rejected);
            continue;
        }
        let is_installed = !c.installed.is_empty() || c.runtime_model.is_some();
        let runtime_may_download = opts.may_download
            && opts
                .download_runtimes
                .as_ref()
                .is_none_or(|runtimes| runtimes.contains(&c.runtime));
        if !is_installed && !runtime_may_download {
            reject(
                "not installed, and downloads are off or the registry cannot be reached".into(),
                &mut rejected,
            );
            continue;
        }
        if c.weights == 0 {
            reject("its size is unknown".into(), &mut rejected);
            continue;
        }
        let steps = context_steps(opts.context_target, opts.context_floor, c.max_context);
        if steps.is_empty() {
            reject(
                format!(
                    "its longest context ({}) is below the floor ({})",
                    c.max_context, opts.context_floor
                ),
                &mut rejected,
            );
            continue;
        }
        let mut chosen = None;
        let mut smallest: Option<(u64, u64, u64)> = None;
        for ctx in steps {
            // A copy that is already loaded at this context or more costs nothing to use again.
            let held = loaded
                .iter()
                .filter(|l| c.installed.iter().any(|m| m.tag == l.tag) || l.tag == c.tag)
                .filter(|l| l.context.unwrap_or(0) >= ctx)
                .map(|l| l.size)
                .max()
                .unwrap_or(0);
            let b = budget(mem, opts, held);
            let known = (c.runtime == "ollama")
                .then(|| measured.get(&(c.tag.clone(), ctx)).copied())
                .flatten();
            let Some(bytes) = known.or_else(|| estimate(c.weights, c.geometry.as_ref(), ctx))
            else {
                break;
            };
            smallest = Some((bytes, ctx, b.budget));
            if bytes <= b.budget {
                let existing = c
                    .installed
                    .iter()
                    .find(|m| m.configured_context == Some(ctx));
                chosen = Some(Choice {
                    tag: c.tag.clone(),
                    run_tag: existing
                        .map(|m| m.tag.clone())
                        .unwrap_or_else(|| derived_tag(&opts.tag_namespace, &c.tag, ctx)),
                    run_tag_exists: existing.is_some(),
                    context: ctx,
                    bytes,
                    measured: known.is_some(),
                    tier: c.tier,
                    installed: is_installed,
                    download_bytes: (!is_installed).then_some(c.weights),
                    verified: c.verified,
                    runtime: c.runtime.clone(),
                    model: c.model.clone(),
                    rationale: format!(
                        "{}; {}{}; fits at {}k within {} GiB",
                        if c.verified {
                            format!("verified with {}", opts.harness)
                        } else {
                            format!("owner allowed unverified model ({})", c.note)
                        },
                        if c.runtime_order == 0 {
                            "preferred runtime order"
                        } else {
                            "runtime variant order"
                        },
                        if is_installed { "; installed" } else { "" },
                        ctx / 1024,
                        gib(b.budget)
                    ),
                    budget: b,
                });
                break;
            }
        }
        match (chosen, smallest) {
            (Some(choice), _) => fits.push((c.order, choice)),
            (None, Some((bytes, ctx, b))) => reject(
                format!(
                    "too big: {} GiB at a {}k context is over the budget of {} GiB",
                    gib(bytes),
                    ctx / 1024,
                    gib(b)
                ),
                &mut rejected,
            ),
            (None, None) => reject(
                "its size cannot be estimated (no measurement and no geometry)".into(),
                &mut rejected,
            ),
        }
    }
    // Models that only fit below the comfortable context come after every model that fits at it.
    // Then the tier (the user's own list first, in the user's order); within a tier what is
    // installed before what needs a download, the longer context, and the larger model.
    fits.sort_by_key(|(order, f)| {
        (
            f.context < COMFORTABLE_CONTEXT,
            f.tier,
            if f.tier == 0 { *order } else { 0 },
            !f.installed,
            std::cmp::Reverse(f.context),
            *order,
            if f.runtime == "ollama" { 0 } else { 1 },
        )
    });
    let mut it = fits.into_iter().map(|(_, f)| f);
    Pick {
        chosen: it.next(),
        alternatives: it.collect(),
        rejected,
        budget: base_budget,
    }
}

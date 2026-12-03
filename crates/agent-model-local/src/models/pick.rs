//! The pick: the best local model that fits the budget, and why every other candidate was not
//! taken.

use super::budget::{budget, estimate, Budget};
use super::catalogue::{passed, verification_note, Entry, RuntimeModel, RuntimeVariant};
use super::geometry::Geometry;
use super::inventory::{Loaded, Model};
use super::measured_sizes::Measured;
use super::pick_options::PickOptions;
use crate::sys::{gib, Memory};
use serde::Serialize;
use serde_json::Value;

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
    let mut context = target.min(max);

    while context >= floor && context > 0 {
        steps.push(context);
        context /= 2;
    }

    steps
}

/// The tier of an installed model the catalogue does not list, considered only when the owner
/// allows unverified models.
const UNLISTED_TIER: u64 = 5;

/// One place a candidate comes from: a tag, with its catalogue entry and one of the entry's runtime
/// variants when there are any.
struct Source<'a> {
    tag: &'a str,
    tier: u64,
    entry: Option<&'a Entry>,
    variant: Option<&'a RuntimeVariant>,
    /// The tag's place in the user's own list. Elsewhere the larger model comes first.
    preferred_place: Option<u64>,
    /// 0 for Ollama itself, then the entry's variants in their order.
    runtime_order: u64,
}

impl<'a> Source<'a> {
    /// `tag` as Ollama runs it, followed by each runtime variant its catalogue entry lists.
    fn with_variants(
        tag: &'a str,
        tier: u64,
        entry: Option<&'a Entry>,
        preferred_place: Option<u64>,
    ) -> Vec<Self> {
        let mut sources = vec![Self {
            tag,
            tier,
            entry,
            variant: None,
            preferred_place,
            runtime_order: 0,
        }];

        let variants = match entry {
            Some(entry) => entry.variants.as_slice(),
            None => &[],
        };
        for (number, variant) in variants.iter().enumerate() {
            sources.push(Self {
                tag,
                tier,
                entry,
                variant: Some(variant),
                preferred_place,
                runtime_order: number as u64 + 1,
            });
        }

        sources
    }

    fn runtime(&self) -> &'a str {
        match self.variant {
            Some(variant) => &variant.runtime,
            None => "ollama",
        }
    }

    /// The model's name in its runtime: the variant's own, or the tag in Ollama.
    fn model(&self) -> &'a str {
        match self.variant {
            Some(variant) => &variant.model,
            None => self.tag,
        }
    }

    /// The checks recorded for the variant, or for the entry when Ollama runs it.
    fn checks(&self) -> Option<&'a Value> {
        match (self.variant, self.entry) {
            (Some(variant), _) => Some(&variant.verified),
            (None, Some(entry)) => Some(&entry.verified),

            (None, None) => None,
        }
    }

    fn disk_bytes(&self) -> Option<u64> {
        match (self.variant, self.entry) {
            (Some(variant), _) => Some(variant.disk_bytes),
            (None, Some(entry)) => Some(entry.disk_bytes),

            (None, None) => None,
        }
    }

    fn max_context(&self) -> Option<u64> {
        match (self.variant, self.entry) {
            (Some(variant), _) => Some(variant.max_context),
            (None, Some(entry)) => Some(entry.max_context),

            (None, None) => None,
        }
    }

    /// The variant's geometry, or the entry's when the variant gives none.
    fn geometry(&self) -> Option<Geometry> {
        let of_variant = self.variant.and_then(|variant| variant.geometry.clone());
        let of_entry = self.entry.and_then(|entry| entry.geometry.clone());

        of_variant.or(of_entry)
    }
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

impl Candidate {
    fn is_installed(&self) -> bool {
        !self.installed.is_empty() || self.runtime_model.is_some()
    }
}

/// One context tried for a candidate: what the model needs there and what it may take.
struct Attempt {
    context: u64,
    bytes: u64,
    /// True when `bytes` is Ollama's own measurement, false when it is the estimate.
    measured: bool,
    budget: Budget,
}

impl Attempt {
    fn fits(&self) -> bool {
        self.bytes <= self.budget.budget
    }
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
    let mut fits: Vec<(u64, Choice)> = Vec::new();
    let mut rejected: Vec<Rejected> = Vec::new();

    for candidate in candidates(models, runtime_models, catalogue, opts) {
        match fit(&candidate, mem, loaded, measured, opts, platform) {
            Ok(choice) => fits.push((candidate.order, choice)),
            Err(reason) => rejected.push(Rejected {
                tag: candidate.tag,
                runtime: candidate.runtime,
                reason,
            }),
        }
    }

    // Models that only fit below the comfortable context come after every model that fits at it.
    // Then the tier (the user's own list first, in the user's order); within a tier what is
    // installed before what needs a download, the longer context, and the larger model.
    fits.sort_by_key(|(order, choice)| {
        (
            choice.context < COMFORTABLE_CONTEXT,
            choice.tier,
            if choice.tier == 0 { *order } else { 0 },
            !choice.installed,
            std::cmp::Reverse(choice.context),
            *order,
            if choice.runtime == "ollama" { 0 } else { 1 },
        )
    });

    let mut in_order = fits.into_iter().map(|(_, choice)| choice);

    Pick {
        chosen: in_order.next(),
        alternatives: in_order.collect(),
        rejected,
        budget: budget(mem, opts, 0),
    }
}

/// Every model that could be picked, in the order it is considered: the user's own list, then the
/// catalogue with each entry's runtime variants, then (when unverified models are allowed) what is
/// installed.
fn candidates(
    models: &[Model],
    runtime_models: &[RuntimeModel],
    catalogue: &[Entry],
    opts: &PickOptions,
) -> Vec<Candidate> {
    let mut sources: Vec<Source> = Vec::new();

    for (place, tag) in opts.preferred.iter().enumerate() {
        let entry = catalogue.iter().find(|entry| &entry.tag == tag);
        sources.extend(Source::with_variants(tag, 0, entry, Some(place as u64)));
    }

    for entry in catalogue {
        sources.extend(Source::with_variants(
            &entry.tag,
            entry.tier,
            Some(entry),
            None,
        ));
    }

    if opts.allow_unverified {
        for model in models {
            sources.extend(Source::with_variants(
                &model.base,
                UNLISTED_TIER,
                None,
                None,
            ));
        }
    }

    let mut candidates: Vec<Candidate> = Vec::new();

    for source in sources {
        let is_allowed = match &opts.allowed {
            Some(allowed) => allowed.contains(source.tag),
            None => true,
        };
        let is_listed = candidates.iter().any(|listed| {
            listed.tag == source.tag
                && listed.runtime == source.runtime()
                && listed.model == source.model()
        });
        if !is_allowed || is_listed {
            continue;
        }

        if let Some(candidate) = candidate(&source, models, runtime_models, opts) {
            candidates.push(candidate);
        }
    }

    candidates
}

/// The candidate for `source`, or `None` when nothing is known about it: it is not in the
/// catalogue and no runtime has it.
fn candidate(
    source: &Source,
    models: &[Model],
    runtime_models: &[RuntimeModel],
    opts: &PickOptions,
) -> Option<Candidate> {
    let runtime = source.runtime();
    let name = source.model();

    let mut installed: Vec<Model> = Vec::new();
    if runtime == "ollama" {
        for model in models {
            if model.base == source.tag || model.tag == source.tag {
                installed.push(model.clone());
            }
        }
    }

    // The installed copy the facts are read from: the tag itself, or else the first tag made of it.
    let exact_tag = installed.iter().find(|model| model.tag == source.tag);
    let in_ollama = exact_tag.or(installed.first());
    let in_runtime = runtime_models
        .iter()
        .find(|known| known.runtime == runtime && known.model == name);

    if source.entry.is_none() && in_ollama.is_none() && in_runtime.is_none() {
        return None;
    }

    // The user's own order within tier 0; elsewhere the larger model comes first.
    let order = match source.preferred_place {
        Some(place) => place,
        None => {
            let installed_parameters = in_ollama.and_then(|model| model.parameters);
            let listed_parameters = source.entry.and_then(|entry| entry.parameters);
            u64::MAX - installed_parameters.or(listed_parameters).unwrap_or(0)
        }
    };

    // Each fact is taken from the first place that knows it: the runtime that has the model, then
    // what Ollama has installed, then the catalogue.
    let runtime_size = in_runtime.map(|known| known.size).filter(|size| *size > 0);
    let ollama_size = in_ollama.map(|model| model.size).filter(|size| *size > 0);
    let weights = runtime_size
        .or(ollama_size)
        .or(source.disk_bytes())
        .unwrap_or(0);

    let runtime_context = in_runtime.and_then(|known| known.max_context);
    let ollama_context = in_ollama.and_then(|model| model.max_context);
    let max_context = runtime_context
        .or(ollama_context)
        .or(source.max_context())
        .unwrap_or(COMFORTABLE_CONTEXT);

    let runtime_geometry = in_runtime.and_then(|known| known.geometry.clone());
    let ollama_geometry = in_ollama.and_then(|model| model.geometry.clone());
    let geometry = runtime_geometry.or(ollama_geometry).or(source.geometry());

    // A model no runtime has yet is taken to call tools; its check with the harness decides.
    let tools = match (in_runtime, in_ollama) {
        (Some(known), _) => reports_tools(&known.capabilities),
        (None, Some(model)) => reports_tools(&model.capabilities),
        (None, None) => true,
    };

    let checks = source.checks();
    let verified = match checks {
        Some(checks) => passed(checks, &opts.harness),
        None => false,
    };
    let note = verification_note(checks, &opts.harness);

    let platforms = match source.variant {
        Some(variant) => variant.platforms.clone(),
        None => Vec::new(),
    };
    let runtime_model = in_runtime.cloned();

    Some(Candidate {
        tag: source.tag.to_string(),
        runtime: runtime.to_string(),
        model: name.to_string(),
        runtime_order: source.runtime_order,
        platforms,
        tier: source.tier,
        order,
        weights,
        max_context,
        geometry,
        installed,
        runtime_model,
        verified,
        note,
        tools,
    })
}

fn reports_tools(capabilities: &[String]) -> bool {
    capabilities.iter().any(|capability| capability == "tools")
}

/// The longest context at which `candidate` fits the budget, or why it is not taken.
fn fit(
    candidate: &Candidate,
    mem: &Memory,
    loaded: &[Loaded],
    measured: &Measured,
    opts: &PickOptions,
    platform: &str,
) -> Result<Choice, String> {
    if candidate.runtime == "mlx" && opts.harness != "opencode" {
        return Err("MLX runs through OpenCode; select the OpenCode local harness".into());
    }

    let runs_here = candidate.platforms.is_empty()
        || candidate
            .platforms
            .iter()
            .any(|supported| supported == platform);
    if !runs_here {
        return Err(format!(
            "{} requires {} (this machine is {platform})",
            candidate.runtime,
            candidate.platforms.join(" or ")
        ));
    }

    if !candidate.tools {
        return Err("Ollama does not report tool calling for it".into());
    }

    if !candidate.verified && !opts.allow_unverified {
        return Err(candidate.note.clone());
    }

    let runtime_may_download = match &opts.download_runtimes {
        Some(runtimes) => runtimes.contains(&candidate.runtime),
        None => true,
    };
    let may_download = opts.may_download && runtime_may_download;
    if !candidate.is_installed() && !may_download {
        return Err(
            "not installed, and downloads are off or the registry cannot be reached".into(),
        );
    }

    if candidate.weights == 0 {
        return Err("its size is unknown".into());
    }

    let steps = context_steps(
        opts.context_target,
        opts.context_floor,
        candidate.max_context,
    );
    if steps.is_empty() {
        return Err(format!(
            "its longest context ({}) is below the floor ({})",
            candidate.max_context, opts.context_floor
        ));
    }

    // From the longest context down, stopping at the first that fits or whose size is unknown.
    let mut last_tried: Option<Attempt> = None;
    for context in steps {
        let Some(attempt) = attempt(candidate, context, mem, loaded, measured, opts) else {
            break;
        };

        let fits = attempt.fits();
        last_tried = Some(attempt);
        if fits {
            break;
        }
    }

    let Some(attempt) = last_tried else {
        return Err("its size cannot be estimated (no measurement and no geometry)".into());
    };

    if !attempt.fits() {
        return Err(format!(
            "too big: {} GiB at a {}k context is over the budget of {} GiB",
            gib(attempt.bytes),
            attempt.context / 1024,
            gib(attempt.budget.budget)
        ));
    }

    Ok(choice(candidate, attempt, opts))
}

/// What `candidate` needs at `context` and what it may take, or `None` when its size there is
/// neither measured nor can be estimated.
fn attempt(
    candidate: &Candidate,
    context: u64,
    mem: &Memory,
    loaded: &[Loaded],
    measured: &Measured,
    opts: &PickOptions,
) -> Option<Attempt> {
    let held = held_at(candidate, loaded, context);
    let budget = budget(mem, opts, held);

    let known = if candidate.runtime == "ollama" {
        measured.get(&(candidate.tag.clone(), context)).copied()
    } else {
        None
    };
    let bytes = match known {
        Some(bytes) => bytes,
        None => estimate(candidate.weights, candidate.geometry.as_ref(), context)?,
    };

    Some(Attempt {
        context,
        bytes,
        measured: known.is_some(),
        budget,
    })
}

/// The bytes a loaded copy of `candidate` already holds at `context` or more: using that copy
/// again costs nothing.
fn held_at(candidate: &Candidate, loaded: &[Loaded], context: u64) -> u64 {
    let mut held = 0;

    for copy in loaded {
        let is_installed_tag = candidate
            .installed
            .iter()
            .any(|model| model.tag == copy.tag);
        let is_candidate = is_installed_tag || copy.tag == candidate.tag;
        let covers_context = copy.context.unwrap_or(0) >= context;

        if is_candidate && covers_context {
            held = held.max(copy.size);
        }
    }

    held
}

/// The choice of `candidate` at the context of `attempt`, which fits.
fn choice(candidate: &Candidate, attempt: Attempt, opts: &PickOptions) -> Choice {
    let context = attempt.context;
    let is_installed = candidate.is_installed();

    // An installed tag that already sets this context is run as it is.
    let existing = candidate
        .installed
        .iter()
        .find(|model| model.configured_context == Some(context));
    let run_tag = match existing {
        Some(model) => model.tag.clone(),
        None => derived_tag(&opts.tag_namespace, &candidate.tag, context),
    };

    let download_bytes = if is_installed {
        None
    } else {
        Some(candidate.weights)
    };

    let verification = if candidate.verified {
        format!("verified with {}", opts.harness)
    } else {
        format!("owner allowed unverified model ({})", candidate.note)
    };
    let runtime_order = if candidate.runtime_order == 0 {
        "preferred runtime order"
    } else {
        "runtime variant order"
    };
    let installed_note = if is_installed { "; installed" } else { "" };
    let rationale = format!(
        "{verification}; {runtime_order}{installed_note}; fits at {}k within {} GiB",
        context / 1024,
        gib(attempt.budget.budget)
    );

    Choice {
        tag: candidate.tag.clone(),
        run_tag,
        run_tag_exists: existing.is_some(),
        context,
        bytes: attempt.bytes,
        measured: attempt.measured,
        tier: candidate.tier,
        installed: is_installed,
        download_bytes,
        verified: candidate.verified,
        runtime: candidate.runtime.clone(),
        model: candidate.model.clone(),
        rationale,
        budget: attempt.budget,
    }
}

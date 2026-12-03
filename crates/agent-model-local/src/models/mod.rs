//! Local models: what this machine has and can run, the memory budget and what fits in it, the
//! catalogue of coding models, and the guard that keeps any model above the budget from being
//! loaded, by any path.
//!
//! Ollama is only ever addressed on loopback: every call takes an address [`check_url`] accepted.
//! Unknown stays unknown: a model whose size cannot be measured or estimated is never treated as
//! small.

mod budget;
mod catalogue;
mod geometry;
mod inventory;
mod json_fields;
mod load_guard;
mod measured_sizes;
pub(crate) mod ollama_api;
mod pick;
mod pick_options;

pub use budget::{
    budget, estimate, headroom, Budget, LEVEL_FLOOR_PERCENT, MAX_CEILING_PERCENT, OVERHEAD,
};
pub use catalogue::{catalogue, Entry, RuntimeModel, RuntimeVariant};
pub use geometry::Geometry;
pub use inventory::{
    configured_context, find_program, installed_models, inventory, loaded, model_from, models_dir,
    ollama_status, program_candidates, Inventory, Loaded, Model, Ollama,
};
pub use load_guard::{approve_with, ensure_tag, load_guarded, must_stop_load, unload};
pub use measured_sizes::{
    ensure_tables, loaded_by_app, measured, note_loaded, note_unloaded, record_measured, Measured,
};
pub use ollama_api::{check_url, get, post, DEFAULT_URL};
pub use pick::{
    canonical, context_steps, derived_tag, pick, pick_with_runtimes, platform_key, Choice, Pick,
    Rejected, COMFORTABLE_CONTEXT,
};
pub use pick_options::PickOptions;

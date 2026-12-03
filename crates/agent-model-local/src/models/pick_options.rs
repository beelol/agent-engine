//! What the app sets for the budget and the pick.

use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub struct PickOptions {
    /// Share of total memory one model may take, in percent. More than 50 is treated as 50
    /// ([`MAX_CEILING_PERCENT`](super::MAX_CEILING_PERCENT)).
    pub ceiling_percent: u64,
    /// Free memory that must remain after loading; `None` is max(4 GiB, 10% of total).
    pub headroom: Option<u64>,
    pub context_target: u64,
    pub context_floor: u64,
    /// Tags tried before the catalogue, in order.
    pub preferred: Vec<String>,
    /// Automatic choices are limited to these base tags. `None` allows every eligible model.
    /// Manual guards leave this unset.
    pub allowed: Option<BTreeSet<String>>,
    pub allow_unverified: bool,
    /// When present, only these runtimes may download a missing variant. `None` keeps the legacy
    /// all-runtime behavior for pure callers and fixtures.
    pub download_runtimes: Option<BTreeSet<String>>,
    /// The local harness the verified mark is read for.
    pub harness: String,
    /// Downloads are allowed and the registry can be reached.
    pub may_download: bool,
    /// The namespace of the tags created to run a model at a context (`<namespace>/<model>:<n>k`).
    pub tag_namespace: String,
}

impl Default for PickOptions {
    fn default() -> Self {
        Self {
            ceiling_percent: 40,
            headroom: None,
            context_target: 65536,
            context_floor: 16384,
            preferred: Vec::new(),
            allowed: None,
            allow_unverified: false,
            download_runtimes: None,
            harness: "opencode".into(),
            may_download: false,
            tag_namespace: "local".into(),
        }
    }
}

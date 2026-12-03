//! The memory budget one model may take, and the estimate of what a model needs.

use super::geometry::Geometry;
use super::pick_options::PickOptions;
use crate::sys::{Memory, Pressure, GIB};
use serde::Serialize;

/// Compute buffers on top of the weights and the KV cache. 0.4 GiB was observed; kept conservative.
pub const OVERHEAD: u64 = GIB;

pub const MAX_CEILING_PERCENT: u64 = 50;

#[derive(Serialize, Clone, Debug)]
pub struct Budget {
    pub total: u64,
    pub available: u64,
    pub headroom: u64,
    pub ceiling_percent: u64,
    /// total × ceiling: protects the machine from the model.
    pub ceiling_share: u64,
    /// available − headroom: protects the model from everything else that is running.
    pub ceiling_now: u64,
    /// The system's own account of free memory, where it gives one (macOS), less the floor kept
    /// so that a load does not take the machine to where it reports pressure.
    pub ceiling_level: Option<u64>,
    pub level: Option<i64>,
    pub level_floor: i64,
    pub budget: u64,
    pub pressure: Pressure,
    pub note: Option<String>,
}

/// The system's own free-memory percentage that a load must leave. On a macOS machine with
/// 128 GiB, the system reported pressure from about 40% down while "available" still read 24 GiB:
/// a 14 GiB load that fitted `available − headroom` took it there. Five points are kept above
/// that.
pub const LEVEL_FLOOR_PERCENT: i64 = 45;

pub fn headroom(total: u64, configured: Option<u64>) -> u64 {
    match configured {
        Some(headroom) => headroom,
        None => (4 * GIB).max(total / 10),
    }
}

/// `min(total × ceiling, available − headroom)`, and where the system gives its own free-memory
/// level, no more than what keeps that level above the floor. `reclaimable` is memory the
/// candidate itself already holds (it is loaded), which loading it again would not take a second
/// time. A warning from the system lowers the ceiling by ten points; at critical pressure nothing
/// may be loaded.
pub fn budget(mem: &Memory, opts: &PickOptions, reclaimable: u64) -> Budget {
    let mut percent = opts.ceiling_percent.min(MAX_CEILING_PERCENT);
    let mut note = None;
    if mem.pressure == Pressure::Warn {
        percent = percent.saturating_sub(10).max(10);
        note =
            Some("the system reports memory pressure; the ceiling is ten points lower".to_string());
    }

    let headroom = headroom(mem.total, opts.headroom);
    let ceiling_share = mem.total / 100 * percent;
    let ceiling_now = (mem.available + reclaimable).saturating_sub(headroom);
    let ceiling_level = match mem.level {
        Some(level) => {
            let above_floor = (level - LEVEL_FLOOR_PERCENT).clamp(0, 100) as u64;
            Some(mem.total / 100 * above_floor + reclaimable)
        }
        None => None,
    };

    let mut budget = ceiling_share.min(ceiling_now);
    if let Some(ceiling_level) = ceiling_level {
        budget = budget.min(ceiling_level);
    }

    if mem.pressure == Pressure::Critical {
        budget = 0;
        note =
            Some("the system reports critical memory pressure; nothing may be loaded".to_string());
    }

    Budget {
        total: mem.total,
        available: mem.available,
        headroom,
        ceiling_percent: percent,
        ceiling_share,
        ceiling_now,
        ceiling_level,
        level: mem.level,
        level_floor: LEVEL_FLOOR_PERCENT,
        budget,
        pressure: mem.pressure,
        note,
    }
}

/// `weights + KV cache(context) + overhead`. `None` when the geometry is unknown: a size that
/// cannot be estimated is never assumed.
pub fn estimate(weights: u64, geometry: Option<&Geometry>, context: u64) -> Option<u64> {
    let kv_cache = geometry?.kv_bytes_per_token() * context;

    Some(weights + kv_cache + OVERHEAD)
}

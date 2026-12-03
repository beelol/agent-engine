//! Platform boundary for memory and disk: total memory, what is available right now and the
//! system's own pressure signal, read from the operating system. macOS asks the
//! kernel directly; Linux reads `/proc`. Nothing here is tuned to one machine, and what cannot be
//! read is reported as unknown, never as zero.

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

pub const GIB: u64 = 1024 * 1024 * 1024;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
    Unknown,
}

impl Pressure {
    pub fn parse(s: &str) -> Self {
        match s {
            "normal" => Self::Normal,
            "warn" => Self::Warn,
            "critical" => Self::Critical,

            _ => Self::Unknown,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct Memory {
    /// Installed memory in bytes.
    pub total: u64,
    /// Bytes a new process could take now without paging: free, inactive and purgeable pages on
    /// macOS (the numbers `vm_stat` prints); `MemAvailable` on Linux.
    pub available: u64,
    pub pressure: Pressure,
    /// The system's own free-memory percentage where it reports one (macOS `kern.memorystatus_level`).
    pub level: Option<i64>,
    /// Where the numbers came from, for the inventory and the evidence.
    pub source: String,
}

/// A machine described in a JSON file instead of read from the system
/// (`{"total": bytes, "available": bytes, "pressure": "normal|warn|critical", "level": percent}`), so
/// tests can describe other machines and squeeze memory.
pub fn fixture(path: &Path) -> Result<Memory> {
    let text = std::fs::read_to_string(path)?;
    let machine: Value = serde_json::from_str(&text)?;

    let Some(total) = machine["total"].as_u64() else {
        bail!("memory fixture needs total");
    };
    let Some(available) = machine["available"].as_u64() else {
        bail!("memory fixture needs available");
    };
    let pressure = machine["pressure"].as_str().unwrap_or("normal");

    Ok(Memory {
        total,
        available,
        pressure: Pressure::parse(pressure),
        level: machine["level"].as_i64(),
        source: format!("fixture {}", path.display()),
    })
}

#[cfg(target_os = "macos")]
fn sysctl<T: Copy>(name: &str) -> Result<T> {
    let c = std::ffi::CString::new(name)?;
    let mut value: T = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<T>();
    let rc = unsafe {
        libc::sysctlbyname(
            c.as_ptr(),
            &mut value as *mut T as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || len != std::mem::size_of::<T>() {
        bail!("sysctl {name}: {}", std::io::Error::last_os_error());
    }

    Ok(value)
}

/// The machine's memory now, from the operating system.
#[cfg(target_os = "macos")]
pub fn read() -> Result<Memory> {
    let total: u64 = sysctl("hw.memsize")?;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    #[allow(deprecated)]
    let rc = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            &mut stats as *mut _ as *mut libc::integer_t,
            &mut count,
        )
    };
    if rc != 0 {
        bail!("host_statistics64 failed with {rc}");
    }

    // `vm_stat` prints "Pages free" without the speculative pages; the same is done here so the
    // numbers can be compared with it.
    let free = (stats.free_count as u64).saturating_sub(stats.speculative_count as u64);
    let available = (free + stats.inactive_count as u64 + stats.purgeable_count as u64) * page;
    let level = sysctl::<i32>("kern.memorystatus_level").ok().map(i64::from);
    let pressure = match sysctl::<i32>("kern.memorystatus_vm_pressure_level") {
        Ok(1) => Pressure::Normal,
        Ok(2) => Pressure::Warn,
        Ok(4) => Pressure::Critical,
        _ => Pressure::Unknown,
    };

    Ok(Memory {
        total,
        available,
        pressure,
        level,
        source: "macOS kernel (hw.memsize, host_statistics64, kern.memorystatus_*)".into(),
    })
}

#[cfg(target_os = "linux")]
pub fn read() -> Result<Memory> {
    let (total, available) = parse_meminfo(&std::fs::read_to_string("/proc/meminfo")?)?;
    let pressure = std::fs::read_to_string("/proc/pressure/memory")
        .map(|t| parse_psi(&t))
        .unwrap_or(Pressure::Unknown);

    Ok(Memory {
        total,
        available,
        pressure,
        level: None,
        source: "Linux /proc/meminfo and /proc/pressure/memory".into(),
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn read() -> Result<Memory> {
    bail!("memory cannot be read on this platform yet")
}

/// `MemTotal` and `MemAvailable` from `/proc/meminfo`, in bytes.
pub fn parse_meminfo(text: &str) -> Result<(u64, u64)> {
    let total = meminfo_bytes(text, "MemTotal:");
    let available = meminfo_bytes(text, "MemAvailable:");

    match (total, available) {
        (Some(total), Some(available)) => Ok((total, available)),
        _ => bail!("/proc/meminfo has no MemTotal or MemAvailable"),
    }
}

/// One field of `/proc/meminfo`, which gives it in kB, in bytes.
fn meminfo_bytes(text: &str, name: &str) -> Option<u64> {
    let rest = text.lines().find_map(|line| line.strip_prefix(name))?;
    let number = rest.trim().trim_end_matches("kB").trim();
    let kilobytes: u64 = number.parse().ok()?;

    Some(kilobytes * 1024)
}

/// Pressure from Linux PSI (`/proc/pressure/memory`): the share of the last ten seconds in which
/// all tasks (`full`) or some task (`some`) stalled on memory. 5% or more of `full` is critical,
/// 5% or more of `some` is a warning.
pub fn parse_psi(text: &str) -> Pressure {
    let some = psi_avg10(text, "some");
    let full = psi_avg10(text, "full");

    match (some, full) {
        (_, Some(full)) if full >= 5.0 => Pressure::Critical,
        (Some(some), _) if some >= 5.0 => Pressure::Warn,
        (Some(_), _) => Pressure::Normal,
        _ => Pressure::Unknown,
    }
}

/// The `avg10` value of the PSI line that starts with `kind` (`some` or `full`).
fn psi_avg10(text: &str, kind: &str) -> Option<f64> {
    let line = text.lines().find(|line| line.starts_with(kind))?;
    let value = line
        .split_whitespace()
        .find_map(|field| field.strip_prefix("avg10="))?;

    value.parse().ok()
}

/// Free bytes on the filesystem holding `path` (its nearest existing parent), for downloads.
#[allow(clippy::unnecessary_cast)] // the field types differ between platforms
pub fn disk_free(path: &Path) -> Option<u64> {
    let mut at = path;
    while !at.exists() {
        at = at.parent()?;
    }

    let c = std::ffi::CString::new(at.as_os_str().to_string_lossy().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }

    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

pub fn gib(bytes: u64) -> f64 {
    (bytes as f64 / GIB as f64 * 10.0).round() / 10.0
}

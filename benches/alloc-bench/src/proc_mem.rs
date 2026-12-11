//! Linux `/proc/self` memory and `getrusage` CPU sampling helpers.

use anyhow::{Context as _, Result};
use serde::Serialize;

/// Memory counters read from `/proc/self/status` and `/proc/self/smaps_rollup` (KiB).
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct MemSnapshot {
    /// Peak resident set size (`VmHWM`) in KiB.
    pub vm_hwm_kib: u64,
    /// Current resident set size (`VmRSS`) in KiB.
    pub vm_rss_kib: u64,
    /// Rollup resident set size (`Rss`) in KiB.
    pub smaps_rss_kib: u64,
    /// Rollup proportional set size (`Pss`) in KiB.
    pub smaps_pss_kib: u64,
    /// Rollup private dirty pages (`Private_Dirty`) in KiB.
    pub private_dirty_kib: u64,
    /// Rollup private clean pages (`Private_Clean`) in KiB.
    pub private_clean_kib: u64,
    /// Rollup `MADV_FREE` lazy-free pages (`LazyFree`) in KiB.
    pub lazy_free_kib: u64,
}

/// Reads current process memory counters from `/proc/self/status` and `/proc/self/smaps_rollup`.
pub fn read_mem() -> Result<MemSnapshot> {
    let status =
        std::fs::read_to_string("/proc/self/status").context("reading /proc/self/status")?;
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup")
        .context("reading /proc/self/smaps_rollup")?;
    Ok(MemSnapshot {
        vm_hwm_kib: kib_field(&status, "VmHWM:")?,
        vm_rss_kib: kib_field(&status, "VmRSS:")?,
        smaps_rss_kib: kib_field(&rollup, "Rss:")?,
        smaps_pss_kib: kib_field(&rollup, "Pss:")?,
        private_dirty_kib: kib_field(&rollup, "Private_Dirty:")?,
        private_clean_kib: kib_field(&rollup, "Private_Clean:")?,
        lazy_free_kib: kib_field(&rollup, "LazyFree:")?,
    })
}

/// The KiB of the field `key` (`VmRSS:   1234 kB`) of a `/proc` file.
fn kib_field(text: &str, key: &str) -> Result<u64> {
    let value = text
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.split_whitespace().next())
        .with_context(|| format!("/proc has no field {key}"))?;
    value
        .parse()
        .with_context(|| format!("/proc's {key} is not a number of KiB: {value}"))
}

/// Process CPU usage snapshot from `getrusage(RUSAGE_SELF)` in microseconds.
#[derive(Debug, Clone, Copy)]
pub struct CpuUsage {
    pub user_us: u64,
    pub sys_us: u64,
}

impl CpuUsage {
    /// Reads current process user and system CPU time.
    pub fn now() -> Result<Self> {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        // SAFETY: `usage` points to valid writable storage for `libc::rusage`.
        let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
        anyhow::ensure!(rc == 0, "getrusage(RUSAGE_SELF) failed with rc={rc}");
        // SAFETY: `getrusage` returned 0 and initialized `usage`.
        let usage = unsafe { usage.assume_init() };
        Ok(Self {
            user_us: tv_to_us(usage.ru_utime),
            sys_us: tv_to_us(usage.ru_stime),
        })
    }

    /// Elapsed `(user_ms, sys_ms, total_ms)` since `earlier`.
    pub fn delta_ms(self, earlier: Self) -> (f64, f64, f64) {
        let du = self.user_us.saturating_sub(earlier.user_us) as f64 / 1_000.0;
        let ds = self.sys_us.saturating_sub(earlier.sys_us) as f64 / 1_000.0;
        (du, ds, du + ds)
    }
}

fn tv_to_us(tv: libc::timeval) -> u64 {
    let secs = u64::try_from(tv.tv_sec).expect("getrusage counts no negative seconds");
    let usecs = u64::try_from(tv.tv_usec).expect("getrusage counts no negative microseconds");
    secs.saturating_mul(1_000_000).saturating_add(usecs)
}

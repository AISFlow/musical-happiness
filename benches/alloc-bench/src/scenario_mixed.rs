//! Scenario 3: Mixed allocation sizes and lifetimes (tens of bytes short-lived
//! mixed with tens of KiB to multi-MiB buffers).

use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use anyhow::Result;
use serde::Serialize;

/// Summary metrics for Scenario 3.
#[derive(Debug, Serialize)]
pub struct MixedRssResult {
    pub workers: usize,
    pub live_kib: u64,
    pub peak_live_kib: u64,
    pub steady_rss_kib: u64,
    pub peak_rss_kib: u64,
    pub smaps_pss_kib: u64,
    pub private_dirty_kib: u64,
    pub rss_over_live: f64,
    pub hwm_over_peak_live: f64,
}

/// Deterministic fast PRNG (xorshift64*) with no external dependencies.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn range(&mut self, lo: usize, hi: usize) -> usize {
        let span = u64::try_from(hi - lo + 1).expect("a span of bytes fits in u64");
        lo + usize::try_from(self.next_u64() % span).expect("below the span, a usize")
    }
}

/// Runs Scenario 3 across `workers` threads and samples RSS while steady-state
/// allocations remain live.
pub fn run(workers: usize) -> Result<MixedRssResult> {
    let live_bytes = Arc::new(AtomicU64::new(0));
    let peak_live_bytes = Arc::new(AtomicU64::new(0));
    let sample_barrier = Arc::new(Barrier::new(workers + 1));
    let release_barrier = Arc::new(Barrier::new(workers + 1));

    let mut handles = Vec::with_capacity(workers);
    for wid in 0..workers {
        let live = Arc::clone(&live_bytes);
        let peak = Arc::clone(&peak_live_bytes);
        let b_sample = Arc::clone(&sample_barrier);
        let b_release = Arc::clone(&release_barrier);

        handles.push(std::thread::spawn(move || {
            worker_workload(wid, &live, &peak, &b_sample, &b_release);
        }));
    }

    // Wait until all workers finish churn and hold their steady-state live sets.
    sample_barrier.wait();
    let mem = crate::proc_mem::read_mem()?;
    let live_b = live_bytes.load(Ordering::SeqCst);
    let peak_live_b = peak_live_bytes.load(Ordering::SeqCst);
    release_barrier.wait();

    for handle in handles {
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("mixed_rss worker panicked"))?;
    }

    let live_kib = live_b / 1024;
    let peak_live_kib = peak_live_b / 1024;
    let rss_over_live = if live_kib > 0 {
        mem.vm_rss_kib as f64 / live_kib as f64
    } else {
        0.0
    };
    let hwm_over_peak_live = if peak_live_kib > 0 {
        mem.vm_hwm_kib as f64 / peak_live_kib as f64
    } else {
        0.0
    };

    Ok(MixedRssResult {
        workers,
        live_kib,
        peak_live_kib,
        steady_rss_kib: mem.vm_rss_kib,
        peak_rss_kib: mem.vm_hwm_kib,
        smaps_pss_kib: mem.smaps_pss_kib,
        private_dirty_kib: mem.private_dirty_kib,
        rss_over_live,
        hwm_over_peak_live,
    })
}

fn worker_workload(
    wid: usize,
    live: &AtomicU64,
    peak: &AtomicU64,
    sample_barrier: &Barrier,
    release_barrier: &Barrier,
) {
    let mut rng = Rng::new(
        0x9e37_79b9_7f4a_7c15 ^ u64::try_from(wid + 1).expect("a worker index fits in u64"),
    );
    let mut small_ring: Vec<Vec<u8>> = (0..4_096).map(|_| Vec::new()).collect();
    let mut medium_ring: Vec<Vec<u8>> = (0..128).map(|_| Vec::new()).collect();
    let mut large_ring: Vec<Vec<u8>> = (0..6).map(|_| Vec::new()).collect();
    let mut local_live: u64 = 0;

    // 40,000 steps per worker: heavy short-lived small churn + medium/large buffer turnover.
    for step in 0..40_000_usize {
        // Short-lived tiny objects (24..=512 bytes): allocated and dropped immediately.
        for _ in 0..4 {
            let sz = rng.range(24, 512);
            let mut buf = vec![0_u8; sz];
            touch_pages(&mut buf, step);
            black_box(buf.len());
        }

        // Small retained slot (32..=1024 bytes).
        let s_idx = step % small_ring.len();
        replace_slot(
            &mut small_ring[s_idx],
            rng.range(32, 1_024),
            step,
            live,
            peak,
            &mut local_live,
        );

        // Medium retained slot (16 KiB..=192 KiB).
        if step % 16 == 0 {
            let m_idx = (step / 16) % medium_ring.len();
            replace_slot(
                &mut medium_ring[m_idx],
                rng.range(16 * 1024, 192 * 1024),
                step,
                live,
                peak,
                &mut local_live,
            );
        }

        // Large retained slot (1 MiB..=4 MiB).
        if step % 500 == 0 {
            let l_idx = (step / 500) % large_ring.len();
            replace_slot(
                &mut large_ring[l_idx],
                rng.range(1024 * 1024, 4 * 1024 * 1024),
                step,
                live,
                peak,
                &mut local_live,
            );
        }
    }

    sample_barrier.wait();
    release_barrier.wait();
    black_box((small_ring.len(), medium_ring.len(), large_ring.len()));
    live.fetch_sub(local_live, Ordering::Relaxed);
}

fn replace_slot(
    slot: &mut Vec<u8>,
    new_len: usize,
    seed: usize,
    live: &AtomicU64,
    peak: &AtomicU64,
    local_live: &mut u64,
) {
    let old_len = u64::try_from(slot.len()).expect("a length fits in u64");
    let add_len = u64::try_from(new_len).expect("a length fits in u64");
    let mut next = vec![0_u8; new_len];
    touch_pages(&mut next, seed);
    *slot = next;
    *local_live = local_live.saturating_sub(old_len).saturating_add(add_len);
    let current = if add_len >= old_len {
        live.fetch_add(add_len - old_len, Ordering::Relaxed) + (add_len - old_len)
    } else {
        live.fetch_sub(old_len - add_len, Ordering::Relaxed)
            .saturating_sub(old_len - add_len)
    };
    peak.fetch_max(current, Ordering::Relaxed);
}

fn touch_pages(buf: &mut [u8], seed: usize) {
    let mark = u8::try_from(seed & 0xff).expect("masked to a byte") | 1;
    let mut i = 0;
    while i < buf.len() {
        buf[i] = mark;
        i += 4096;
    }
    if let Some(last) = buf.last_mut() {
        *last = mark;
    }
}

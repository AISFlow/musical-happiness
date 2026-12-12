//! Scenario 4: Memory spike on live worker threads followed by an idle period
//! (60–180 s), measuring how much RSS returns to the OS (`VmRSS` and `smaps_rollup`).

use std::hint::black_box;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::Serialize;

use crate::proc_mem::MemSnapshot;

/// A timed memory reading during the post-spike idle window.
#[derive(Debug, Serialize)]
pub struct IdleSample {
    pub elapsed_secs: u64,
    pub mem: MemSnapshot,
}

/// Summary metrics for Scenario 4.
#[derive(Debug, Serialize)]
pub struct SpikeIdleResult {
    pub idle_secs: u64,
    pub baseline: MemSnapshot,
    pub peak: MemSnapshot,
    pub after_drop: MemSnapshot,
    pub final_idle: MemSnapshot,
    pub spike_delta_kib: u64,
    pub returned_kib: u64,
    pub returned_pct: f64,
    pub samples: Vec<IdleSample>,
}

/// Runs Scenario 4: holds a small ~8 MiB baseline, creates a ~320 MiB mixed
/// multi-threaded spike across live worker threads (retaining ~1% interleaved
/// objects to model long-lived session/cache fragmentation), drops the rest
/// while keeping worker threads alive (like a Tokio runtime), and idles for
/// `idle_secs` seconds.
pub fn run(workers: usize, idle_secs: u64) -> Result<SpikeIdleResult> {
    let baseline_hold: Vec<Vec<u8>> = (0..128)
        .map(|i| {
            let mut b = vec![0_u8; 64 * 1024];
            touch(&mut b, i);
            b
        })
        .collect();
    let baseline = crate::proc_mem::read_mem()?;

    let per_worker_kib = 320 * 1024 / workers.max(1);
    let peak_ready_barrier = Arc::new(Barrier::new(workers + 1));
    let drop_start_barrier = Arc::new(Barrier::new(workers + 1));
    let dropped_barrier = Arc::new(Barrier::new(workers + 1));
    let done_barrier = Arc::new(Barrier::new(workers + 1));
    let mut handles = Vec::with_capacity(workers);

    for wid in 0..workers {
        let b_peak = Arc::clone(&peak_ready_barrier);
        let b_drop_start = Arc::clone(&drop_start_barrier);
        let b_dropped = Arc::clone(&dropped_barrier);
        let b_done = Arc::clone(&done_barrier);
        handles.push(std::thread::spawn(move || {
            let retained = spike_worker(wid, per_worker_kib, &b_peak, &b_drop_start, &b_dropped);
            // Stay alive throughout the idle window, just like Tokio runtime workers.
            b_done.wait();
            black_box(retained.len());
        }));
    }

    peak_ready_barrier.wait();
    let peak = crate::proc_mem::read_mem()?;
    drop_start_barrier.wait();
    // Wait until every worker has dropped its transient spike allocations.
    dropped_barrier.wait();
    let after_drop = crate::proc_mem::read_mem()?;

    let mut samples = vec![IdleSample {
        elapsed_secs: 0,
        mem: after_drop,
    }];

    let start = Instant::now();
    let checkpoints = [5_u64, 15, 30, 60, 90, 120, 180];
    for &cp in &checkpoints {
        if cp >= idle_secs {
            break;
        }
        sleep_until(start, Duration::from_secs(cp));
        samples.push(IdleSample {
            elapsed_secs: cp,
            mem: crate::proc_mem::read_mem()?,
        });
    }
    sleep_until(start, Duration::from_secs(idle_secs));
    let final_idle = crate::proc_mem::read_mem()?;
    samples.push(IdleSample {
        elapsed_secs: idle_secs,
        mem: final_idle,
    });

    // Release live worker threads now that idle measurements are complete.
    done_barrier.wait();
    for handle in handles {
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("spike worker panicked"))?;
    }
    black_box(baseline_hold.len());

    let spike_delta_kib = peak.vm_rss_kib.saturating_sub(baseline.vm_rss_kib);
    let returned_kib = peak.vm_rss_kib.saturating_sub(final_idle.vm_rss_kib);
    let returned_pct = if spike_delta_kib > 0 {
        (returned_kib as f64 / spike_delta_kib as f64) * 100.0
    } else {
        0.0
    };

    Ok(SpikeIdleResult {
        idle_secs,
        baseline,
        peak,
        after_drop,
        final_idle,
        spike_delta_kib,
        returned_kib,
        returned_pct,
        samples,
    })
}

fn spike_worker(
    wid: usize,
    per_worker_kib: usize,
    peak_ready_barrier: &Barrier,
    drop_start_barrier: &Barrier,
    dropped_barrier: &Barrier,
) -> Vec<Vec<u8>> {
    let mut transient = Vec::new();
    let mut retained = Vec::new();

    // Interleave small (256..1024 B), medium (16..64 KiB), and large (1..2 MiB)
    // allocations, retaining ~0.5% of small/medium allocations so arenas cannot
    // trivially unmap whole contiguous regions unless the allocator purges pages.
    let small_count = (per_worker_kib * 40 / 100) * 2;
    let med_count = (per_worker_kib * 35 / 100) / 32;
    let large_count = ((per_worker_kib * 25 / 100) / 2048).max(1);

    for i in 0..small_count {
        let len = 256 + ((i * 97 + wid * 31) % 768);
        let mut v = vec![0_u8; len];
        touch(&mut v, wid ^ i);
        if i % 200 == 0 {
            retained.push(v);
        } else {
            transient.push(v);
        }
    }
    for i in 0..med_count {
        let len = 16 * 1024 + ((i * 4093 + wid * 512) % (48 * 1024));
        let mut v = vec![0_u8; len];
        touch(&mut v, wid ^ i);
        if i % 200 == 0 {
            retained.push(v);
        } else {
            transient.push(v);
        }
    }
    for i in 0..large_count {
        let mut v = vec![0_u8; 2 * 1024 * 1024];
        touch(&mut v, wid ^ i);
        transient.push(v);
    }

    peak_ready_barrier.wait();
    drop_start_barrier.wait();
    black_box(transient.len());
    drop(transient);
    dropped_barrier.wait();
    retained
}

fn sleep_until(start: Instant, target: Duration) {
    if let Some(rem) = target.checked_sub(start.elapsed()) {
        std::thread::sleep(rem);
    }
}

fn touch(buf: &mut [u8], seed: usize) {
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

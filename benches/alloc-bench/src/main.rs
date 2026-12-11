//! The global allocator benchmark: four workloads of `fvoci-server`, each measured in a
//! process of its own so that its peak RSS (`VmHWM`) and the allocator's caches are its
//! own. It prints one JSON line per run.
//!
//! ```text
//! fvoci-alloc-bench board-json [--workers N] [--iters 150]     # 2,000-card board, p50/p99/p99.9
//! fvoci-alloc-bench cross-thread [--max-threads N] [--items 120] # lindera + PROPFIND over mpsc
//! fvoci-alloc-bench mixed-rss [--workers 4]                     # RSS against live bytes
//! fvoci-alloc-bench spike-idle [--workers 4] [--idle-secs 65]   # RSS given back when idle
//! ```
//!
//! A host that runs other work proves nothing in one run: build one binary per allocator
//! (see `allocator.rs`), pin them to the same cores (`taskset -c`), run the allocators
//! in turn for five rounds or more, and call a difference real only when it is larger
//! than the spread of `system` against itself.

mod allocator;
mod proc_mem;
mod scenario_board;
mod scenario_cross_thread;
mod scenario_mixed;
mod scenario_spike;

use anyhow::{Context as _, Result, bail};
use serde::Serialize;

#[derive(Debug, Serialize)]
struct Output<T: Serialize> {
    allocator: &'static str,
    arch: &'static str,
    scenario: &'static str,
    result: T,
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(scenario) = args.first().map(String::as_str) else {
        bail!("usage: fvoci-alloc-bench <board-json|cross-thread|mixed-rss|spike-idle> [options]");
    };
    let rest = &args[1..];

    match scenario {
        "board-json" => {
            let workers = flag_usize(rest, "--workers")?.unwrap_or_else(default_workers);
            let iters = flag_usize(rest, "--iters")?.unwrap_or(150);
            let res = scenario_board::run(workers, iters)?;
            print_json("board-json", res)?;
        }
        "cross-thread" => {
            let max_threads = flag_usize(rest, "--max-threads")?.unwrap_or_else(default_workers);
            let items = flag_usize(rest, "--items")?.unwrap_or(120);
            let counts: Vec<usize> = [1, 2, 4, 8]
                .into_iter()
                .filter(|&t| t <= max_threads)
                .collect();
            let res = scenario_cross_thread::run(&counts, items)?;
            print_json("cross-thread", res)?;
        }
        "mixed-rss" => {
            let workers = flag_usize(rest, "--workers")?.unwrap_or(4);
            let res = scenario_mixed::run(workers)?;
            print_json("mixed-rss", res)?;
        }
        "spike-idle" => {
            let workers = flag_usize(rest, "--workers")?.unwrap_or(4);
            let idle_secs = flag_u64(rest, "--idle-secs")?.unwrap_or(65);
            let res = scenario_spike::run(workers, idle_secs)?;
            print_json("spike-idle", res)?;
        }
        other => bail!("unknown scenario {other:?}"),
    }
    Ok(())
}

fn print_json<T: Serialize>(scenario: &'static str, result: T) -> Result<()> {
    let out = Output {
        allocator: allocator::NAME,
        arch: std::env::consts::ARCH,
        scenario,
        result,
    };
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

fn default_workers() -> usize {
    std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4)
        .min(8)
}

fn flag_usize(args: &[String], name: &str) -> Result<Option<usize>> {
    let Some(pos) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    let val = args
        .get(pos + 1)
        .with_context(|| format!("missing value for {name}"))?;
    let parsed = val
        .parse::<usize>()
        .with_context(|| format!("parsing {name}={val}"))?;
    anyhow::ensure!(parsed > 0, "{name} must be positive");
    Ok(Some(parsed))
}

fn flag_u64(args: &[String], name: &str) -> Result<Option<u64>> {
    let Some(pos) = args.iter().position(|a| a == name) else {
        return Ok(None);
    };
    let val = args
        .get(pos + 1)
        .with_context(|| format!("missing value for {name}"))?;
    let parsed = val
        .parse::<u64>()
        .with_context(|| format!("parsing {name}={val}"))?;
    Ok(Some(parsed))
}

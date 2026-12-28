//! Subunit splitting and `libtest` filter construction for `cargo xtask test --part`.
//!
//! A whole `api` integration test target holds ~1,600 tests (~25 minutes on PostgreSQL),
//! which alone would dominate any shard of `--part`. When `--part` divides a database into
//! two or more parts, `api` becomes two logical subunits (`api/1` and `api/2`), and default
//! weights place `api/1`, `api/2` and `store` into separate shards while distributing
//! medium and smaller units across the shards when no `--times` file is given. After the
//! chosen targets are built, `-- --list --format terse` enumerates the binary's exact test
//! names so each subunit receives a compact module-prefix + `--skip` filter (with `--exact`
//! fallback) whose matched set partitions the binary without missing or repeating a test.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};

use super::units::{DOC, LIBS, Part, Unit};

/// The integration test unit whose ~1,600 tests dominate the runs.
const API_UNIT: &str = "api";

/// The integration test unit of `fvoci-store`, the next heaviest target on PostgreSQL.
const STORE_UNIT: &str = "store";

/// How many logical subunits [`API_UNIT`] is split into when `--part` has at least two parts.
const API_SUBUNITS: usize = 2;

/// `API_SUBUNITS` as `f64`, for splitting a recorded whole `api` runtime across halves.
const API_SUBUNITS_DIVISOR: f64 = 2.0;

/// Default weight (seconds) of each [`API_UNIT`] subunit when unrecorded.
///
/// Calibrated from PR #104 CI run `45602006012` (2026-11-25, 4-vCPU `ubuntu-24.04` runners,
/// where 800/800/500/1 piled all the non-`api` targets of the workspace onto `3/3` at
/// `18m27s` vs `1/3` `8m30s` and `2/3` `6m28s`): setting
/// `api/*` to `600`, `store` to `450`, `libs` & `collab` to `120`, `regression` & `doc` to
/// `60`, and other units to `10` keeps `api/1`, `api/2`, and `store`+`libs` on separate
/// shards (`1/3`, `2/3`, `3/3`) while sharing the remaining targets evenly across all three.
const DEFAULT_API_SUBUNIT_SECONDS: f64 = 600.0;

/// Default weight (seconds) of [`STORE_UNIT`] when unrecorded (see [`DEFAULT_API_SUBUNIT_SECONDS`]).
const DEFAULT_STORE_SECONDS: f64 = 450.0;

/// Default weight (seconds) of medium units (`libs`, `collab`) when unrecorded.
const DEFAULT_MEDIUM_SECONDS: f64 = 120.0;

/// Default weight (seconds) of modest units (`regression`, `doc`) when unrecorded.
const DEFAULT_MODEST_SECONDS: f64 = 60.0;

/// Default weight (seconds) of every other unit (and filtered `--ignored` subsets) when unrecorded.
const DEFAULT_OTHER_SECONDS: f64 = 10.0;

/// What [`prepare_part`] computes for one subunit from its target's `--list` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedSlice {
    /// Harness filter arguments (`[FILTER ..., "--skip", ...]`, or `["--exact", ...]`).
    pub(crate) filter: Vec<String>,
    /// How many tests (`passed + failed + ignored`) `libtest` must report for this slice.
    pub(crate) expected_tests: usize,
    /// Total unique tests listed by the target binary.
    pub(crate) total_tests: usize,
    /// Hex SHA-256 of the sorted unique test list, so shard logs can be compared.
    pub(crate) list_sha256: String,
}

/// The `--unit` target name underlying `unit_name`: `"api"` for `"api/1"`, else `unit_name`.
pub(crate) fn base_name(unit_name: &str) -> &str {
    unit_name
        .split_once('/')
        .map_or(unit_name, |(base, _)| base)
}

/// Expands whole [`API_UNIT`] into [`API_SUBUNITS`] logical subunits when `part` has at
/// least two shards. Ignored/filtered units (such as S3's `with_s3` subset) stay whole.
pub(crate) fn expand_units(units: Vec<Unit>, part: Part) -> Vec<Unit> {
    if part.count() < API_SUBUNITS {
        return units;
    }
    let mut expanded = Vec::with_capacity(units.len() + API_SUBUNITS - 1);
    for unit in units {
        if unit.name == API_UNIT
            && unit.flags.is_empty()
            && unit.filter.is_empty()
            && unit.slice.is_none()
        {
            for index in 1..=API_SUBUNITS {
                expanded.push(Unit {
                    name: format!("{}/{index}", unit.name),
                    slice: Part::new(index, API_SUBUNITS),
                    ..unit.clone()
                });
            }
        } else {
            expanded.push(unit);
        }
    }
    expanded
}

/// Built-in CI weight hint for a single `unit` when no recorded time applies to it.
fn default_unit_weight(unit: &Unit) -> f64 {
    if unit.flags == ["--ignored"] || (!unit.filter.is_empty() && unit.slice.is_none()) {
        DEFAULT_OTHER_SECONDS
    } else if unit.slice.is_some() {
        DEFAULT_API_SUBUNIT_SECONDS
    } else if unit.name == API_UNIT {
        DEFAULT_API_SUBUNIT_SECONDS * API_SUBUNITS_DIVISOR
    } else if unit.name == STORE_UNIT {
        DEFAULT_STORE_SECONDS
    } else if matches!(unit.name.as_str(), LIBS | "collab") {
        DEFAULT_MEDIUM_SECONDS
    } else if matches!(unit.name.as_str(), "regression" | DOC) {
        DEFAULT_MODEST_SECONDS
    } else {
        DEFAULT_OTHER_SECONDS
    }
}

/// Weights for `units`: uses each unit's recorded time from `recorded` when finite and
/// non-negative, else splits a recorded whole parent's time evenly across its subunits,
/// else falls back per unit to [`default_unit_weight`].
pub(crate) fn weigh_units(units: &[Unit], recorded: &HashMap<String, f64>) -> HashMap<String, f64> {
    let valid = |name: &str| {
        recorded
            .get(name)
            .copied()
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
    };
    units
        .iter()
        .map(|unit| {
            let weight = valid(&unit.name)
                .or_else(|| {
                    let slice = unit.slice?;
                    let divisor =
                        u32::try_from(slice.count()).map_or(API_SUBUNITS_DIVISOR, f64::from);
                    valid(base_name(&unit.name)).map(|whole| whole / divisor)
                })
                .unwrap_or_else(|| default_unit_weight(unit));
            (unit.name.clone(), weight)
        })
        .collect()
}

/// Lists every test and benchmark name of an already-built `cargo test` target via
/// `-- --list --format terse`, keeping `packages` so Cargo reuses the preceding build.
///
/// # Errors
///
/// Fails if `cargo test -- --list` cannot be started, exits non-zero, or lists no tests.
pub(crate) fn list_tests(
    root: &Path,
    cargo: &OsStr,
    packages: &[&str],
    targets: &[String],
) -> Result<Vec<String>> {
    let arguments: Vec<&str> = ["test", "--locked"]
        .into_iter()
        .chain(packages.iter().copied())
        .chain(targets.iter().map(String::as_str))
        .chain(["--", "--list", "--format", "terse"])
        .collect();
    let output = Command::new(cargo)
        .args(&arguments)
        .current_dir(root)
        .output()
        .with_context(|| format!("starting `cargo {}`", arguments.join(" ")))?;
    if !output.status.success() {
        bail!(
            "`cargo {}` ended with {}: {}",
            arguments.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8(output.stdout)
        .context("reading test list from `--list --format terse`")?;
    let tests = parse_listed_tests(&text);
    if tests.is_empty() {
        bail!("no tests listed for `{}`", targets.join(" "));
    }
    Ok(tests)
}

/// Parses `libtest`'s `--list --format terse` output into sorted, unique test names.
fn parse_listed_tests(output: &str) -> Vec<String> {
    output
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter_map(|line| {
            line.strip_suffix(": test")
                .or_else(|| line.strip_suffix(": benchmark"))
        })
        .map(str::to_owned)
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect()
}

/// Computes the filter, expected count, total count, and list SHA-256 for `part` of `tests`.
pub(crate) fn prepare_part(tests: &[String], part: Part) -> PreparedSlice {
    let unique: BTreeSet<&str> = tests.iter().map(String::as_str).collect();
    let sorted: Vec<&str> = unique.into_iter().collect();
    let mut hasher = Sha256::new();
    for &name in &sorted {
        hasher.update(name.as_bytes());
        hasher.update(b"\n");
    }
    let list_sha256 = crate::times::hexadecimal(&hasher.finalize());
    if sorted.is_empty() {
        return PreparedSlice {
            filter: Vec::new(),
            expected_tests: 0,
            total_tests: 0,
            list_sha256,
        };
    }
    let wanted = slice_sorted(&sorted, part);
    let expected_tests = wanted.len();
    let filter = build_slice_filter(&sorted, &wanted, part);
    PreparedSlice {
        filter,
        expected_tests,
        total_tests: sorted.len(),
        list_sha256,
    }
}

/// Top-level module key (`"boards::"`) for a module test, or the bare test name itself.
fn group_key(test_name: &str) -> String {
    match test_name.split_once("::") {
        Some((module, _)) => format!("{module}::"),
        None => test_name.to_owned(),
    }
}

/// Deterministic `part` slice of sorted, unique `tests`: cuts along top-level module
/// boundaries closest to equal test counts when there are enough modules, else by index.
fn slice_sorted<'a>(sorted: &[&'a str], part: Part) -> Vec<&'a str> {
    let total = sorted.len();
    let count = part.count();
    let index = part.index();
    let mut grouped: BTreeMap<String, Vec<&'a str>> = BTreeMap::new();
    for &test in sorted {
        grouped.entry(group_key(test)).or_default().push(test);
    }
    let groups: Vec<(String, Vec<&'a str>)> = grouped.into_iter().collect();
    if groups.len() < count {
        let start = (index - 1) * total / count;
        let end = index * total / count;
        return sorted[start..end].to_vec();
    }
    let mut prefix = Vec::with_capacity(groups.len() + 1);
    prefix.push(0_usize);
    for (_, members) in &groups {
        prefix.push(prefix.last().copied().unwrap_or(0) + members.len());
    }
    let mut bounds = Vec::with_capacity(count + 1);
    bounds.push(0_usize);
    for cut in 1..count {
        let prev = bounds.last().copied().unwrap_or(0);
        let max_end = groups.len() - (count - cut);
        let best = ((prev + 1)..=max_end)
            .min_by_key(|&candidate| ((prefix[candidate] * count).abs_diff(cut * total), candidate))
            .unwrap_or(prev + 1);
        bounds.push(best);
    }
    bounds.push(groups.len());
    groups[bounds[index - 1]..bounds[index]]
        .iter()
        .flat_map(|(_, members)| members.iter().copied())
        .collect()
}

/// Builds non-empty `libtest` filter arguments for `wanted` within `sorted` whenever
/// `part.count() > 1` (even if a 1-test binary gave `1/2` all of `sorted`, so a populated
/// subunit never has an empty `filter`).
fn build_slice_filter(sorted: &[&str], wanted: &[&str], part: Part) -> Vec<String> {
    if wanted.is_empty() {
        // No Rust test name is empty; `--exact ""` makes libtest run 0 tests cleanly.
        return vec!["--exact".to_owned(), String::new()];
    }
    if part.count() == 1 && wanted.len() == sorted.len() {
        return Vec::new();
    }
    if let Some(compact) = compact_prefix_filter(sorted, wanted) {
        let exact_bytes: usize = 8 + wanted.iter().map(|name| name.len() + 1).sum::<usize>();
        let compact_bytes: usize = compact.iter().map(|word| word.len() + 1).sum();
        if compact_bytes <= exact_bytes {
            return compact;
        }
    }
    std::iter::once("--exact".to_owned())
        .chain(wanted.iter().map(|&name| name.to_owned()))
        .collect()
}

/// Builds a module-prefix + `--skip` filter when substring matching separates `wanted`
/// from `sorted \ wanted` cleanly.
fn compact_prefix_filter(sorted: &[&str], wanted: &[&str]) -> Option<Vec<String>> {
    let wanted_set: BTreeSet<&str> = wanted.iter().copied().collect();
    let raw_positives: BTreeSet<String> = wanted.iter().map(|&test| group_key(test)).collect();
    // Drop any prefix that already contains a shorter chosen prefix (e.g. `org_admin::`
    // when `admin::` is in the same slice).
    let positives: Vec<String> = raw_positives
        .iter()
        .filter(|candidate| {
            !raw_positives
                .iter()
                .any(|other| other.len() < candidate.len() && candidate.contains(other.as_str()))
        })
        .cloned()
        .collect();
    let mut skips: BTreeSet<String> = BTreeSet::new();
    for &other in sorted {
        if wanted_set.contains(other) {
            continue;
        }
        if !positives.iter().any(|pos| other.contains(pos.as_str()))
            || skips.iter().any(|skip| other.contains(skip.as_str()))
        {
            continue;
        }
        let module = group_key(other);
        if !wanted.iter().any(|&want| want.contains(module.as_str())) {
            skips.insert(module);
        } else if !wanted.iter().any(|&want| want.contains(other)) {
            skips.insert(other.to_owned());
        } else {
            return None;
        }
    }
    let mut arguments = positives;
    for skip in skips {
        arguments.push("--skip".to_owned());
        arguments.push(skip);
    }
    sorted
        .iter()
        .all(|&test| libtest_matches(&arguments, test) == wanted_set.contains(test))
        .then_some(arguments)
}

/// Evaluates `libtest`'s filter rules (`[FILTER ...]`, `--exact`, `--skip SKIP`) on `test_name`.
fn libtest_matches(arguments: &[String], test_name: &str) -> bool {
    let mut exact = false;
    let mut filters: Vec<&str> = Vec::new();
    let mut skips: Vec<&str> = Vec::new();
    let mut iter = arguments.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        match arg {
            "--exact" => exact = true,
            "--skip" => {
                if let Some(skip) = iter.next() {
                    skips.push(skip);
                }
            }
            other if !other.starts_with('-') => filters.push(other),
            _ => {}
        }
    }
    let matches_one = |pattern: &str| {
        if exact {
            test_name == pattern
        } else {
            test_name.contains(pattern)
        }
    };
    let included = filters.is_empty() || filters.iter().any(|&pattern| matches_one(pattern));
    included && !skips.iter().any(|&pattern| matches_one(pattern))
}

#[cfg(test)]
mod tests;

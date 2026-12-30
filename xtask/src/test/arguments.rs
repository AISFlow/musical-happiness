//! The arguments a suite is run with: what they are built from, and what a choice that ran
//! nothing chose wrongly.

use anyhow::{Result, bail};

use super::Suite;
use super::report::UnitResult;
use super::units::Unit;

/// Refuses to run a split subunit whose `filter` was not populated first, so a bug never
/// silently runs the whole binary in every shard.
pub(super) fn ensure_subunit_filter(unit: &Unit) -> Result<()> {
    if unit.slice.is_some() && unit.filter.is_empty() {
        bail!(
            "subunit `{}` has no harness filter populated before running",
            unit.name
        );
    }
    Ok(())
}

/// The `cargo test --no-run` that builds what the chosen units run, if anything: all of
/// the suite's packages' tests when every unit runs, as `cargo test` builds them, else
/// the targets of the chosen units. Documentation tests are built as they run.
pub(super) fn build_arguments(suite: Suite, all: &[Unit], chosen: &[Unit]) -> Option<Vec<String>> {
    let mut arguments: Vec<String> = ["test", "--locked", "--no-run"]
        .iter()
        .chain(suite.packages())
        .map(|&argument| argument.to_owned())
        .collect();
    if suite != Suite::S3 && chosen == all {
        return Some(arguments);
    }
    let mut seen: Vec<&[String]> = Vec::new();
    let mut targets = Vec::new();
    for unit in chosen.iter().filter(|unit| !unit.is_doc()) {
        if !seen.contains(&unit.targets.as_slice()) {
            seen.push(&unit.targets);
            targets.extend(unit.targets.iter().cloned());
        }
    }
    if targets.is_empty() {
        return None;
    }
    arguments.extend(targets);
    Some(arguments)
}

/// What is wrong with the tests that `arguments` for the harness chose, which ran in
/// `results`, the units of `suite`: they were none, or some of the names of a rerun
/// line (`-- --exact` and names) are of no test the harness named (run or ignored).
/// Either proves nothing. When a binary of a unit is not accounted for (it died, a
/// signal stopped it, cargo's count was not read), its tests are not all known, and
/// nothing is said of them: the unit failed.
pub(super) fn chose_wrongly(
    suite: Suite,
    arguments: &[String],
    results: &[&UnitResult],
) -> Option<String> {
    if arguments.is_empty()
        || !results
            .iter()
            .all(|result| result.every_binary_accounted_for())
    {
        return None;
    }
    let seen = |name: &String| {
        results
            .iter()
            .any(|result| result.run.report.seen_tests.contains(name))
    };
    if results.iter().all(|result| {
        let report = &result.run.report;
        report.passed == 0 && report.failed == 0 && report.seen_tests.is_empty()
    }) {
        return Some(format!(
            "`{}` chose no test of {}",
            arguments.join(" "),
            suite.name()
        ));
    }
    let unseen: Vec<&str> = exact_names(arguments)
        .unwrap_or_default()
        .iter()
        .filter(|name| !seen(name))
        .map(String::as_str)
        .collect();
    (!unseen.is_empty()).then(|| {
        format!(
            "no test of {} is named {}: a name that moved, or a rerun of another source",
            suite.name(),
            unseen.join(", ")
        )
    })
}

/// The names of arguments for the harness that are `--exact` and names only, as the
/// rerun lines of the summary give them.
pub(super) fn exact_names(arguments: &[String]) -> Option<&[String]> {
    match arguments {
        [exact, names @ ..]
            if exact == "--exact"
                && !names.is_empty()
                && names.iter().all(|name| !name.starts_with('-')) =>
        {
            Some(names)
        }
        _ => None,
    }
}

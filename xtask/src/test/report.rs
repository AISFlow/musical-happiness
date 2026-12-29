//! The end of `cargo xtask test`'s summary: the time of every unit, the tests that
//! failed with the command that runs them again, and the tests that were flaky.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use super::harness::UnitRun;
use super::shards;
use super::units::DOC;
use crate::times::{Scope, TestName, UnitTime, Verdict};

/// One unit after its turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnitResult {
    /// The name of its suite, `postgres` or `s3` ([`crate::test::Suite`]).
    pub(crate) database: &'static str,
    pub(crate) unit: String,
    pub(crate) scope: Scope,
    /// Expected `passed + failed + ignored` count when this unit is a `--part` subunit.
    pub(crate) expected_tests: Option<usize>,
    pub(crate) run: UnitRun,
}

impl UnitResult {
    /// Returns `(counted, expected)` when a whole, non-interrupted subunit run reported a
    /// different total test count (`passed + failed + ignored`) than its `--list` slice.
    pub(crate) fn wrong_test_count(&self) -> Option<(u64, u64)> {
        if self.run.interrupted || self.scope != Scope::Whole {
            return None;
        }
        let want = u64::try_from(self.expected_tests?).ok()?;
        let report = &self.run.report;
        let counted = report
            .passed
            .saturating_add(report.failed)
            .saturating_add(report.ignored);
        (counted != want).then_some((counted, want))
    }

    /// Whether it failed: its command failed, its harness named a failure, a test binary
    /// of it never reported, or a subunit ran fewer/more tests than its slice listed.
    pub(crate) fn failed(&self) -> bool {
        let report = &self.run.report;
        !self.run.succeeded
            || !report.failed_tests.is_empty()
            || !report.every_binary_finished()
            || self.wrong_test_count().is_some()
    }

    /// Passed, failed, or interrupted: a signal that asks to stop (Ctrl-C) ended its
    /// command.
    pub(crate) fn verdict(&self) -> Verdict {
        if self.run.interrupted {
            Verdict::Interrupted
        } else if self.failed() {
            Verdict::Failed
        } else {
            Verdict::Passed
        }
    }

    /// Whether every test binary of it is accounted for: no signal stopped it (the
    /// binaries after the one it stopped in did not start), every binary that started
    /// reported, and a command that failed had cargo count its failed binaries, no more
    /// than those whose result was a failure (none that died after its result, no build
    /// that failed). Without the count (cargo killed) they are not known.
    pub(crate) fn every_binary_accounted_for(&self) -> bool {
        let report = &self.run.report;
        !self.run.interrupted
            && report.every_binary_finished()
            && (self.run.succeeded
                || self
                    .run
                    .failed_targets
                    .is_some_and(|targets| targets > 0 && targets <= report.failed_binaries))
    }

    /// Whether the names of its failed tests are all its failures: every binary is
    /// accounted for, any subunit test-count invariant matched, and the harness named as
    /// many failures as it counted.
    fn every_failure_named(&self) -> bool {
        self.wrong_test_count().is_none()
            && self.every_binary_accounted_for()
            && self.run.report.names_every_failure()
    }

    /// Whether its failures run again by name. Documentation tests do not: rustdoc
    /// cuts the arguments for their harness at spaces, and every name of one has some.
    fn reruns_by_name(&self) -> bool {
        self.unit != DOC && !self.run.report.failed_tests.is_empty() && self.every_failure_named()
    }

    pub(crate) fn time(&self) -> UnitTime {
        let report = &self.run.report;
        UnitTime {
            database: self.database.to_owned(),
            unit: self.unit.clone(),
            scope: self.scope,
            verdict: self.verdict(),
            seconds: self.run.elapsed.as_secs_f64(),
            passed: report.passed,
            failed: report.failed,
            ignored: report.ignored,
            failed_tests: report.failed_tests.clone(),
            every_failure_named: self.every_failure_named(),
        }
    }
}

/// The commands that run the failures of `results` again: for each suite, one for
/// the tests named (every unit given runs every name, so a name also runs in a unit
/// that has a test of that name and passed it), and one for the units whose failures
/// were not all named, or are documentation tests, which run whole.
pub(crate) fn reruns(results: &[UnitResult]) -> Vec<String> {
    let mut databases: Vec<&str> = Vec::new();
    for result in results.iter().filter(|result| result.failed()) {
        if !databases.contains(&result.database) {
            databases.push(result.database);
        }
    }
    let mut commands = Vec::new();
    for database in databases {
        let failed = results
            .iter()
            .filter(|result| result.database == database && result.failed());
        let (named, whole): (Vec<&UnitResult>, Vec<&UnitResult>) =
            failed.partition(|result| result.reruns_by_name());
        let command = |units: &[&UnitResult]| {
            let mut command = if database == "s3" {
                "cargo xtask test --s3".to_owned()
            } else {
                "cargo xtask test".to_owned()
            };
            let mut seen: Vec<&str> = Vec::new();
            for result in units {
                let unit = shards::base_name(&result.unit);
                if !seen.contains(&unit) {
                    seen.push(unit);
                    command.push_str(" --unit ");
                    command.push_str(unit);
                }
            }
            command
        };
        if !named.is_empty() {
            let mut line = command(&named);
            line.push_str(" -- --exact");
            let mut given: Vec<&str> = Vec::new();
            for name in named
                .iter()
                .flat_map(|result| &result.run.report.failed_tests)
            {
                if !given.contains(&name.as_str()) {
                    given.push(name);
                    line.push(' ');
                    line.push_str(&shell_word(name));
                }
            }
            commands.push(line);
        }
        if !whole.is_empty() {
            commands.push(command(&whole));
        }
    }
    commands
}

/// The tests that passed in `results` and failed before, in `earlier`, with when the
/// run they failed in started; and the units that failed before without naming every
/// failure and passed whole now.
pub(crate) fn flaky(
    results: &[UnitResult],
    earlier: &BTreeMap<TestName, u64>,
) -> Vec<(TestName, u64)> {
    let mut flaky = Vec::new();
    for result in results {
        let name = |test: Option<&String>| TestName {
            database: result.database.to_owned(),
            unit: match test {
                Some(_) => shards::base_name(&result.unit).to_owned(),
                None => result.unit.clone(),
            },
            test: test.cloned(),
        };
        let whole = name(None);
        if result.scope == Scope::Whole && !result.failed() {
            if let Some(&started) = earlier.get(&whole) {
                flaky.push((whole, started));
            }
            if !result.unit.contains('/') {
                for (earlier_name, &started) in earlier {
                    if earlier_name.database == result.database
                        && earlier_name.test.is_none()
                        && earlier_name.unit != result.unit
                        && shards::base_name(&earlier_name.unit) == result.unit
                    {
                        flaky.push((earlier_name.clone(), started));
                    }
                }
            }
        }
        let report = &result.run.report;
        // A name can be in two binaries of a unit and fail in one, or not be reached
        // in one that died: a pass of it in the other is no pass of the test.
        let passes = report
            .passed_tests
            .iter()
            .filter(|test| report.every_binary_finished() && !report.failed_tests.contains(test));
        for test in passes {
            let named = name(Some(test));
            if let Some(&started) = earlier.get(&named) {
                flaky.push((named, started));
            }
        }
    }
    flaky
}

/// The lines after the steps' summary.
pub(crate) fn lines(results: &[UnitResult], flaky: &[(TestName, u64)], now_unix: u64) -> String {
    let mut text = String::new();
    if !results.is_empty() {
        text.push_str("\ntime by unit, slowest first\n");
        let mut slowest: Vec<&UnitResult> = results.iter().collect();
        slowest.sort_by_key(|result| std::cmp::Reverse(result.run.elapsed));
        for result in slowest {
            let report = &result.run.report;
            let _ = writeln!(
                text,
                "  {:>9}  {}  {:<8}  {}  ({} passed, {} failed, {} ignored)",
                clock(result.run.elapsed),
                match result.verdict() {
                    Verdict::Passed => "PASS",
                    Verdict::Interrupted => "STOP",
                    Verdict::Failed | Verdict::Skipped => "FAIL",
                },
                result.database,
                result.unit,
                report.passed,
                report.failed,
                report.ignored
            );
        }
    }
    let failed: Vec<&UnitResult> = results.iter().filter(|result| result.failed()).collect();
    if !failed.is_empty() {
        text.push_str("\nfailed tests\n");
        for result in failed {
            let _ = writeln!(text, "  {} {}:", result.database, result.unit);
            for name in &result.run.report.failed_tests {
                let _ = writeln!(text, "    {name}");
            }
            if result.run.interrupted {
                text.push_str("    (stopped before its end: it runs again whole)\n");
            } else if let Some((counted, want)) = result.wrong_test_count() {
                let _ = writeln!(
                    text,
                    "    (expected {want} tests in this shard, harness counted {counted}: \
                     it runs again whole)"
                );
            } else if result.unit == DOC {
                text.push_str(
                    "    (rustdoc cuts a name at its spaces: the documentation tests run \
                     again whole)\n",
                );
            } else if !result.reruns_by_name() {
                text.push_str(
                    "    (a failure has no name, a test binary never reported, or cargo's \
                     count of failed binaries was not read: see the output above; it runs \
                     again whole)\n",
                );
            }
        }
        text.push_str("run them again:\n");
        for command in reruns(results) {
            let _ = writeln!(text, "  {command}");
        }
    }
    if !flaky.is_empty() {
        text.push_str(
            "\nflaky: failed in an earlier run of this same source, passed in this one \
             (the earlier run stays failed)\n",
        );
        for (name, started) in flaky {
            let _ = writeln!(
                text,
                "  {} {}: {}  (failed {} ago)",
                name.database,
                name.unit,
                name.test.as_deref().unwrap_or("(the whole unit)"),
                clock(Duration::from_secs(now_unix.saturating_sub(*started)))
            );
        }
    }
    text
}

/// A span as `1h02m`, `3m07.2s` or `4.1s`.
fn clock(span: Duration) -> String {
    let seconds = span.as_secs();
    if seconds >= 3600 {
        format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60)
    } else if seconds >= 60 {
        format!("{}m{:04.1}s", seconds / 60, span.as_secs_f64() % 60.0)
    } else {
        format!("{:.1}s", span.as_secs_f64())
    }
}

/// `word` as one word of a POSIX shell's command line.
fn shell_word(word: &str) -> Cow<'_, str> {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-:./=+,@%".contains(c));
    if plain {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(format!("'{}'", word.replace('\'', r"'\''")))
    }
}

#[cfg(test)]
mod tests;

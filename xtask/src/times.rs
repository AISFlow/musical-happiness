//! The time file, `target/xtask-times.jsonl`: one line of JSON for every run of
//! `cargo xtask check` and `cargo xtask test`, with how long each step, each build and
//! each unit of tests took, and which tests failed.
//!
//! Lines are only ever added. A test that failed in one run and passed in a later run
//! of the same source stays failed in the first line and is named flaky in the second.
//! `jq -s . target/xtask-times.jsonl` reads the whole file; `cargo xtask test --part`
//! takes such a file for the weights of its parts.

use std::collections::{BTreeMap, HashMap};
use std::fs::OpenOptions;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::steps::{self, Outcome, Ran};

/// Where the time file is, under the workspace root.
pub(crate) const TIMES_FILE: &str = "target/xtask-times.jsonl";

/// One run of a task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Record {
    /// `check` or `test`.
    pub(crate) task: String,
    /// When the run started, in seconds since 1970 (UTC).
    pub(crate) started_unix: u64,
    pub(crate) source: Source,
    /// The arguments the task was given.
    pub(crate) arguments: Vec<String>,
    /// What `FVOCI_TEST_CPUS` said, if it was set.
    pub(crate) test_cpus: Option<usize>,
    /// The `RUST_TEST_THREADS` the tests ran with, the caller's or `FVOCI_TEST_CPUS`'s.
    pub(crate) test_threads: Option<String>,
    pub(crate) seconds: f64,
    pub(crate) verdict: Verdict,
    pub(crate) steps: Vec<StepTime>,
    /// The builds of the test binaries, one for each suite the run covered.
    pub(crate) builds: Vec<BuildTime>,
    pub(crate) units: Vec<UnitTime>,
    /// Tests that failed in an earlier run of the same source and passed in this one.
    pub(crate) flaky: Vec<TestName>,
}

/// The code a run ran: the commit, and a digest of what was changed and not committed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Source {
    pub(crate) commit: String,
    /// Empty when nothing was changed.
    pub(crate) changes: String,
}

/// How a step, a unit or a run ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Verdict {
    #[default]
    Passed,
    Failed,
    Skipped,
    Interrupted,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct StepTime {
    pub(crate) name: String,
    pub(crate) verdict: Verdict,
    pub(crate) seconds: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct BuildTime {
    pub(crate) database: String,
    pub(crate) verdict: Verdict,
    pub(crate) seconds: f64,
}

/// How much of a unit ran.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Scope {
    /// The unit as a run takes it.
    #[default]
    Whole,
    /// The tests that arguments for its harness chose: the names of a rerun.
    Chosen,
}

/// One unit of tests: one `cargo test` of one database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct UnitTime {
    pub(crate) database: String,
    pub(crate) unit: String,
    pub(crate) scope: Scope,
    pub(crate) verdict: Verdict,
    pub(crate) seconds: f64,
    pub(crate) passed: u64,
    pub(crate) failed: u64,
    pub(crate) ignored: u64,
    pub(crate) failed_tests: Vec<String>,
    /// Whether `failed_tests` are all its failures: false when a signal stopped it, a
    /// test binary never reported, a failure had no name, or the command failed and
    /// cargo's count of failed binaries was not read (cargo killed), or was more than
    /// the binaries whose result was a failure, or none was a failure (a build).
    pub(crate) every_failure_named: bool,
}

/// A test of a unit of a database; with no name, the whole unit.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct TestName {
    pub(crate) database: String,
    pub(crate) unit: String,
    pub(crate) test: Option<String>,
}

/// When a run started, by the calendar and by the clock that measures it, and the
/// source it started on.
#[derive(Debug, Clone)]
pub(crate) struct Clock {
    wall: SystemTime,
    started: Instant,
    root: PathBuf,
    source: Source,
}

impl Clock {
    /// Starts the clock of a run in the checkout at `root`.
    pub(crate) fn start(root: &Path) -> Self {
        Self {
            wall: SystemTime::now(),
            started: Instant::now(),
            root: root.to_owned(),
            source: source(root),
        }
    }

    /// The source the run ran: the one it started on, if it is still the checkout's.
    /// Every unit builds what is there when it starts, so a run during which a file
    /// changed ran no one source, and is of none (its commit is empty).
    fn source_ran(&self) -> Source {
        if source(&self.root) == self.source {
            self.source.clone()
        } else {
            steps::say("    the checkout changed during the run: its record is of no source");
            Source::default()
        }
    }
}

impl Record {
    /// The record of a run of `task` that started at `clock`: its source, arguments
    /// and steps, and its verdict from the steps'.
    pub(crate) fn new(task: &str, clock: &Clock, ran: &Ran) -> Self {
        let steps: Vec<StepTime> = ran
            .results()
            .iter()
            .map(|step| StepTime {
                name: step.name.clone(),
                verdict: match step.outcome {
                    Outcome::Passed => Verdict::Passed,
                    Outcome::Failed(_) => Verdict::Failed,
                    Outcome::Skipped(_) => Verdict::Skipped,
                },
                seconds: step.elapsed.as_secs_f64(),
            })
            .collect();
        let verdict = if ran.interrupted() {
            Verdict::Interrupted
        } else if steps.iter().any(|step| step.verdict == Verdict::Failed) {
            Verdict::Failed
        } else {
            Verdict::Passed
        };
        Self {
            task: task.to_owned(),
            started_unix: unix(clock.wall),
            source: clock.source_ran(),
            arguments: std::env::args_os()
                .skip(1)
                .map(|argument| argument.to_string_lossy().into_owned())
                .collect(),
            test_cpus: crate::cpus::test_cpus().ok().flatten().map(usize::from),
            test_threads: crate::cpus::test_threads()
                .ok()
                .flatten()
                .map(|(_, threads)| threads)
                .or_else(|| std::env::var("RUST_TEST_THREADS").ok()),
            seconds: clock.started.elapsed().as_secs_f64(),
            verdict,
            steps,
            ..Self::default()
        }
    }
}

/// The seconds since 1970 (UTC) of `time`.
fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The seconds since 1970 (UTC) of now.
pub(crate) fn now_unix() -> u64 {
    unix(SystemTime::now())
}

/// The path of the time file of the workspace at `root`.
pub(crate) fn path(root: &Path) -> PathBuf {
    root.join(TIMES_FILE)
}

/// Adds the record of a run to the time file, and says so. A record that cannot be
/// written is said and otherwise left: it changes nothing of the run's verdict.
pub(crate) fn append(root: &Path, record: &Record) {
    let file = path(root);
    match append_to(&file, record) {
        Ok(()) => steps::say(&format!("times: {TIMES_FILE}")),
        Err(error) => steps::say(&format!("times not written: {error:#}")),
    }
}

fn append_to(file: &Path, record: &Record) -> Result<()> {
    let mut line = serde_json::to_string(record).context("writing the record as JSON")?;
    line.push('\n');
    if let Some(directory) = file.parent() {
        std::fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
    }
    append_line(file, line).with_context(|| format!("appending to {}", file.display()))
}

/// Adds `line` at the end of `file`, on a line of its own: after a last line cut short
/// (a run killed as it wrote), which would otherwise take it along.
fn append_line(file: &Path, mut line: String) -> std::io::Result<()> {
    let mut opened = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(file)?;
    if opened.seek(SeekFrom::End(0))? > 0 {
        let mut last = [0_u8];
        opened.seek(SeekFrom::End(-1))?;
        opened.read_exact(&mut last)?;
        if last != *b"\n" {
            line.insert(0, '\n');
        }
    }
    opened.write_all(line.as_bytes())
}

/// The records of a time file, oldest first. A file that is not there has none; a line
/// that is no record (cut short, or of another shape) is passed over.
///
/// # Errors
///
/// Fails if the file is there and cannot be read.
pub(crate) fn read(file: &Path) -> Result<Vec<Record>> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", file.display()));
        }
    };
    // Line by line: a line cut inside a character spoils itself, not the file.
    Ok(bytes
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .collect())
}

/// A time file given on the command line, every line of which must be a record of a
/// run of `check` or `test`. Machines that share a run each read their copy, and a copy
/// cut short or of another kind (a JSON error a download saved) would weigh the units
/// otherwise and share them out otherwise.
///
/// # Errors
///
/// Fails if the file cannot be read, holds no record, or holds a line that is not one.
pub(crate) fn read_given(file: &Path) -> Result<Given> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let text = String::from_utf8(bytes)
        .with_context(|| format!("{} is no time file: not UTF-8", file.display()))?;
    let records = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            let not_one = || format!("{}:{}: not a record of a run", file.display(), index + 1);
            let record: Record = serde_json::from_str(line).with_context(not_one)?;
            // Every field has a default: any JSON object would read as a record.
            if !matches!(record.task.as_str(), "check" | "test") || record.started_unix == 0 {
                bail!(not_one());
            }
            Ok(record)
        })
        .collect::<Result<Vec<Record>>>()?;
    if records.is_empty() {
        bail!("{} holds no record of a run", file.display());
    }
    Ok(Given {
        records,
        sha256: hexadecimal(&Sha256::digest(text.as_bytes())),
    })
}

/// The records of a time file given on the command line.
#[derive(Debug)]
pub(crate) struct Given {
    pub(crate) records: Vec<Record>,
    /// The SHA-256 of the file, for machines that share a run to compare.
    pub(crate) sha256: String,
}

/// How long each unit of `database` took, from the latest test run that ran it whole
/// and passed: a rerun of some of its tests, a unit cut short or one whose tests
/// failed fast says little of how long it takes.
pub(crate) fn unit_seconds(records: &[Record], database: &str) -> HashMap<String, f64> {
    let mut seconds = HashMap::new();
    for unit in records
        .iter()
        .filter(|record| record.task == "test")
        .flat_map(|record| &record.units)
        .filter(|unit| {
            unit.database == database
                && unit.scope == Scope::Whole
                && unit.verdict == Verdict::Passed
                && unit.seconds.is_finite()
        })
    {
        seconds.insert(unit.unit.clone(), unit.seconds);
    }
    seconds
}

/// The tests that failed in the test runs of `source`, each with when the latest of
/// those runs started. A unit that failed without naming every failure is there whole
/// too, as a test with no name. A unit that was interrupted failed nothing (the units
/// of its run before it did), and without a commit no run is known to be of the same
/// source.
pub(crate) fn failures_of(records: &[Record], source: &Source) -> BTreeMap<TestName, u64> {
    let mut failures = BTreeMap::new();
    if source.commit.is_empty() {
        return failures;
    }
    for record in records
        .iter()
        .filter(|record| record.task == "test" && record.source == *source)
    {
        for unit in record
            .units
            .iter()
            .filter(|unit| unit.verdict == Verdict::Failed)
        {
            let name = |test: Option<&String>| TestName {
                database: unit.database.clone(),
                unit: match test {
                    Some(_) => crate::test::base_unit_name(&unit.unit).to_owned(),
                    None => unit.unit.clone(),
                },
                test: test.cloned(),
            };
            if !unit.every_failure_named || unit.failed_tests.is_empty() {
                failures.insert(name(None), record.started_unix);
            }
            for test in &unit.failed_tests {
                failures.insert(name(Some(test)), record.started_unix);
            }
        }
    }
    failures
}

/// The source of the checkout at `root`. Without git, outside a repository, or if git
/// cannot say what changed, the commit is empty, and no two runs are known to be of
/// one source.
pub(crate) fn source(root: &Path) -> Source {
    let git = |arguments: &[&str]| {
        Command::new("git")
            .args(arguments)
            .current_dir(root)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| output.stdout)
    };
    let (Some(commit), Some(status), Some(diff), Some(untracked)) = (
        git(&["rev-parse", "HEAD"]),
        // What a run of the same commit may differ by: the changes to tracked files,
        // and the files git does not track yet (a new test is one), by name and content.
        git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"]),
        git(&["diff", "HEAD", "--binary"]),
        git(&["ls-files", "-z", "--others", "--exclude-standard"]),
    ) else {
        return Source::default();
    };
    let changes = if status.is_empty() {
        String::new()
    } else {
        let mut hasher = Sha256::new().chain_update(&status).chain_update(&diff);
        for file in untracked
            .split(|&byte| byte == 0)
            .filter(|file| !file.is_empty())
        {
            hasher.update(file);
            hasher.update([0]);
            hasher.update(std::fs::read(root.join(file_name(file))).unwrap_or_default());
            hasher.update([0]);
        }
        hexadecimal(&hasher.finalize())
    };
    Source {
        commit: String::from_utf8_lossy(&commit).trim().to_owned(),
        changes,
    }
}

/// A path git gave as bytes (elsewhere than on Unix, read as UTF-8).
fn file_name(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Bytes in lowercase hexadecimal, as `fvoci_model::lower_hex` writes them: xtask builds
/// before the product and depends on none of its crates.
pub(crate) fn hexadecimal(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .map(|nibble| char::from(DIGITS[usize::from(nibble)]))
        .collect()
}

#[cfg(test)]
mod tests;

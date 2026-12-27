//! `cargo xtask check`, the step "lengths ratchet": a file and a function grow only while
//! they are short.
//!
//! A file of at most [`GROWING_FILE_LINES`] lines where the change is measured from
//! ([`Against`]), of tests or not, may not grow past that; a longer one may not grow at
//! all; a new file is held as one that had no lines. A function is held the same way to
//! [`GROWING_FUNCTION_LINES`] ([`functions`]): the step "lengths" lets tests have twice
//! as much, and this keeps that for the tests that were longer already. The limits of the
//! step "lengths" hold over this as well.
//!
//! What a file had there is read from git, without a list: the lines `git diff
//! --numstat` counts from that commit for the files the change touched (a file moved is
//! the file it was; one git reads as binary is counted from its blob), none for a file
//! git does not track yet, and what it has now for every other. A checkout without that
//! commit (a shallow clone) fails the step and says what to fetch. The step "lengths"
//! reads no git, so that its tests run in any checkout.

mod functions;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use anyhow::{Context as _, Result, bail};

use super::{DIRECTORIES, Length, MAX_FUNCTION_LINES, Subject};
use crate::files::{self, git};
use crate::steps;

/// The most lines a file grows to; a longer one does not grow.
pub(crate) const GROWING_FILE_LINES: usize = 500;

/// The most lines a function grows to, of tests or not; a longer one does not grow.
pub(crate) const GROWING_FUNCTION_LINES: usize = MAX_FUNCTION_LINES;

/// The branch a change is measured against where nothing names another.
const MASTER: &str = "origin/master";

/// Where a change is measured from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Against {
    /// A pull request's run: HEAD is GitHub's test merge, whose first parent is the base
    /// the change was merged into, so a layer of a stack answers for its own lines
    /// alone, wherever the layer below it has moved.
    TestMerge,
    /// A push's run: the commit the branch was at before the push.
    Commit(String),
    /// Elsewhere: where HEAD parted from this branch.
    MergeBase(String),
}

impl Against {
    /// Where a run measures from, given `GITHUB_EVENT_NAME`, `BEFORE` (a push's
    /// `github.event.before`) and `GITHUB_BASE_REF`: on a machine, where no event is
    /// named, from where HEAD parted from `origin/<GITHUB_BASE_REF>`, else
    /// [`MASTER`].
    ///
    /// # Errors
    ///
    /// Fails for a push without the commit before it (one that made the branch has
    /// none: nothing is there to measure from) and for a run of any other event.
    pub(crate) fn of(
        event: Option<&str>,
        before: Option<&str>,
        base_ref: Option<&str>,
    ) -> Result<Self> {
        fn given(value: Option<&str>) -> Option<&str> {
            value.map(str::trim).filter(|value| !value.is_empty())
        }
        match given(event) {
            Some("pull_request") => Ok(Self::TestMerge),
            Some("push") => match given(before) {
                Some(commit) if commit.bytes().any(|byte| byte != b'0') => {
                    Ok(Self::Commit(commit.to_owned()))
                }
                _ => bail!(
                    "the ratchet of the lengths measures a push from the commit before it: \
                     set BEFORE to `github.event.before` (a push that made the branch has \
                     none)"
                ),
            },
            Some(other) => bail!(
                "the ratchet of the lengths measures a pull request or a push, not a run of \
                 {other}"
            ),
            None => Ok(Self::MergeBase(given(base_ref).map_or_else(
                || MASTER.to_owned(),
                |branch| format!("origin/{branch}"),
            ))),
        }
    }

    /// Where this run measures from, as its environment says.
    pub(crate) fn of_environment() -> Result<Self> {
        let read = |name: &str| std::env::var(name).ok();
        Self::of(
            read("GITHUB_EVENT_NAME").as_deref(),
            read("BEFORE").as_deref(),
            read("GITHUB_BASE_REF").as_deref(),
        )
    }

    /// The commit this names in `root`'s repository.
    pub(crate) fn commit(&self, root: &Path) -> Result<String> {
        let commit = match self {
            Self::TestMerge => {
                let hint = "a pull request's run is measured from the first parent of its test \
                            merge: check out the pull request's merge with its parents \
                            (`fetch-depth: 2` at least)";
                git(root, &["rev-parse", "--verify", "--quiet", "HEAD^2"]).context(hint)?;
                git(root, &["rev-parse", "--verify", "--quiet", "HEAD^1"]).context(hint)?
            }
            Self::Commit(commit) => git(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{commit}^{{commit}}"),
                ],
            )
            .with_context(|| {
                format!(
                    "a push is measured from {commit}, which this checkout has not: \
                             fetch its history (in CI, `fetch-depth: 0`)"
                )
            })?,
            Self::MergeBase(base) => {
                git(root, &["merge-base", "HEAD", base]).with_context(|| {
                    let branch = base.trim_start_matches("origin/");
                    format!(
                        "the ratchet of the lengths reads where this change parted from {base}, \
                     and finds no commit in common: fetch its history (`git fetch origin \
                     {branch}`), or name the branch below a stacked one in GITHUB_BASE_REF"
                    )
                })?
            }
        };
        Ok(commit.trim().to_owned())
    }
}

impl fmt::Display for Against {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TestMerge => write!(formatter, "the base of the test merge"),
            Self::Commit(_) => write!(formatter, "the commit before the push"),
            Self::MergeBase(base) => write!(formatter, "where HEAD parted from {base}"),
        }
    }
}

/// What a file the change touched had where it is measured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Was {
    /// The lines git added to it and removed from it since.
    Counted { added: usize, removed: usize },
    /// The lines it had, read from its blob: git counts none in a file it reads as
    /// binary.
    Lines(usize),
}

/// The lines each changed file had where the change is measured from, by its path.
#[derive(Debug, Default)]
pub(crate) struct Before {
    /// The commit measured from, abbreviated, for the messages.
    pub(crate) commit: String,
    /// What each file the change touched had, under its path now.
    pub(crate) changed: HashMap<String, Was>,
    /// Each `.rs` file the change touched: its path now (of one removed, its last) and
    /// its path where the change is measured from.
    pub(crate) paths: Vec<(String, String)>,
    /// The files git does not track yet.
    pub(crate) untracked: HashSet<String>,
}

impl Before {
    /// How many lines `file` had, given the `lines` it has now.
    fn lines_of(&self, file: &str, lines: usize) -> usize {
        if self.untracked.contains(file) {
            return 0;
        }
        match self.changed.get(file) {
            Some(&Was::Counted { added, removed }) => (lines + removed).saturating_sub(added),
            Some(&Was::Lines(had)) => had,
            None => lines,
        }
    }
}

/// A file of `git diff --numstat -z -M`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Its path now.
    pub(crate) path: String,
    /// Its path where the change is measured from: another for a file moved.
    pub(crate) was: String,
    /// The lines added and removed; none for a file git reads as binary.
    pub(crate) counts: Option<(usize, usize)>,
}

/// The step: says each file and function that grew past what it may since [`Against`].
///
/// # Errors
///
/// Fails if git cannot say what the change touched, a file cannot be read, or a file or
/// a function grew past what it may.
pub(crate) fn run(root: &Path) -> Result<()> {
    let against = Against::of_environment()?;
    let before = before(root, &against)?;
    let mut grown = judge(&file_lengths(root)?, &before);
    grown.extend(functions::grown(root, &before)?);
    if grown.is_empty() {
        steps::say(&format!(
            "    no file grew past {GROWING_FILE_LINES} lines and no function past \
             {GROWING_FUNCTION_LINES}, tests included, since {}, {against}",
            before.commit,
        ));
        return Ok(());
    }
    for line in &grown {
        steps::say(&format!("    {line}"));
    }
    steps::say("    a file or a function grows only while it is short: split it");
    bail!("{} files or functions grew past what they may", grown.len())
}

/// The lines of every `.rs` file under [`DIRECTORIES`], as the step "lengths" counts
/// them.
fn file_lengths(root: &Path) -> Result<Vec<Length>> {
    let mut lengths = Vec::new();
    for directory in DIRECTORIES {
        for file in files::rust_files(&root.join(directory))? {
            let source = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            lengths.push(Length {
                subject: Subject::File(files::shown_path(root, &file)),
                lines: source.lines().count(),
                at: 1,
            });
        }
    }
    Ok(lengths)
}

/// Reads from git the commit `against` names and what the change touched since.
///
/// # Errors
///
/// Fails if git cannot find the commit (no history of it) or list the changes.
pub(crate) fn before(root: &Path, against: &Against) -> Result<Before> {
    let commit = against.commit(root)?;
    let mut diff = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "--numstat",
        "-z",
        "-M",
        &commit,
        "--",
    ];
    diff.extend(DIRECTORIES);
    let mut changed = HashMap::new();
    let mut paths = Vec::new();
    for entry in numstat(&git(root, &diff)?)? {
        let is_rust = is_rust(&entry.path);
        if is_rust {
            paths.push((entry.path.clone(), entry.was.clone()));
        }
        let was = match entry.counts {
            Some((added, removed)) => Was::Counted { added, removed },
            None if is_rust => {
                let had = text_at(root, &commit, &entry.was)?;
                Was::Lines(had.map_or(0, |text| text.lines().count()))
            }
            None => continue,
        };
        changed.insert(entry.path, was);
    }
    let mut others = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    others.extend(DIRECTORIES);
    let untracked = git(root, &others)?
        .split('\0')
        .filter(|file| !file.is_empty())
        .map(str::to_owned)
        .collect();
    let short = commit.get(..12).unwrap_or(&commit).to_owned();
    Ok(Before {
        commit: short,
        changed,
        paths,
        untracked,
    })
}

fn is_rust(file: &str) -> bool {
    Path::new(file)
        .extension()
        .is_some_and(|extension| extension == "rs")
}

/// What `file` held at `commit`; none where it was not there.
fn text_at(root: &Path, commit: &str, file: &str) -> Result<Option<String>> {
    if git(root, &["ls-tree", "-z", commit, "--", file])?.is_empty() {
        return Ok(None);
    }
    git(root, &["cat-file", "-p", &format!("{commit}:{file}")])
        .with_context(|| format!("the blob of {file} at {commit} does not read"))
        .map(Some)
}

/// The files of `git diff --numstat -z -M`: `added\tremoved\tpath\0`, or for a file
/// moved `added\tremoved\t\0was\0path\0`; `-` for the counts of a binary file.
pub(crate) fn numstat(text: &str) -> Result<Vec<Entry>> {
    let mut fields = text.split('\0');
    let mut entries = Vec::new();
    while let Some(head) = fields.next() {
        if head.is_empty() {
            continue;
        }
        let mut parts = head.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            bail!("a line of git diff --numstat that is none: {head:?}");
        };
        let (was, path) = if path.is_empty() {
            let mut path = || fields.next().filter(|path| !path.is_empty());
            let (Some(was), Some(path)) = (path(), path()) else {
                bail!("a file moved in git diff --numstat without its two paths: {head:?}");
            };
            (was.to_owned(), path.to_owned())
        } else {
            (path.to_owned(), path.to_owned())
        };
        let count = |field: &str| {
            field
                .parse::<usize>()
                .with_context(|| format!("a count of git diff --numstat: {head:?}"))
        };
        let counts = if (added, removed) == ("-", "-") {
            None
        } else {
            Some((count(added)?, count(removed)?))
        };
        entries.push(Entry { path, was, counts });
    }
    Ok(entries)
}

/// Says each file that grew past what it may: one that was at most its limit and is
/// longer than the limit now, or one that was longer and grew.
pub(crate) fn judge(measured: &[Length], before: &Before) -> Vec<String> {
    let mut grown: Vec<String> = measured
        .iter()
        .filter_map(|length| {
            let Subject::File(file) = &length.subject else {
                return None;
            };
            let had = before.lines_of(file, length.lines);
            (length.lines > GROWING_FILE_LINES.max(had)).then(|| {
                format!(
                    "{file}: {} lines, {had} at {}; a file of at most {GROWING_FILE_LINES} \
                     lines may not grow past them, a longer one not at all",
                    length.lines, before.commit,
                )
            })
        })
        .collect();
    grown.sort();
    grown
}

#[cfg(test)]
mod tests;

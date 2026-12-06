//! The ratchet of the step "lengths": a file grows only while it is short.
//!
//! A file of at most [`GROWING_FILE_LINES`] lines where this change parted from its
//! [`base`] (a file of tests: [`GROWING_TEST_FILE_LINES`]) may not grow past that; a
//! longer one may not grow at all; a new file is held as one that had no lines. The
//! limits of [`super::MAX_FILE_LINES`] hold over this as well.
//!
//! What a file had there is read from git, without a list: the lines `git diff
//! --numstat` counts against the merge base for the files the change touched, none for
//! a file git does not track yet, and what it has now for every other. A checkout
//! without the history of the base (a shallow clone in CI) fails the step and says to
//! fetch it.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use super::{DIRECTORIES, Length, Subject, is_test_file};

/// The most lines a file grows to; a longer one does not grow.
pub(crate) const GROWING_FILE_LINES: usize = 500;

/// The most lines a file of tests grows to: twice [`GROWING_FILE_LINES`], as the
/// limits of tests are twice those of code.
pub(crate) const GROWING_TEST_FILE_LINES: usize = 2 * GROWING_FILE_LINES;

/// The branch a change is measured against where nothing names another.
const MASTER: &str = "origin/master";

/// The branch a change is measured against, where it parted from it: in CI that of its
/// pull request (`GITHUB_BASE_REF`, which GitHub sets for one), so that a pull request
/// stacked on another answers for its own lines alone and not for those below it; else
/// [`MASTER`].
fn base() -> String {
    match std::env::var("GITHUB_BASE_REF") {
        Ok(branch) if !branch.trim().is_empty() => format!("origin/{}", branch.trim()),
        _ => MASTER.to_owned(),
    }
}

/// The lines each changed file had at the merge base, by its path from the root.
#[derive(Debug, Default)]
pub(crate) struct Before {
    /// The commit the change parted from its [`base`] at, abbreviated, for the messages.
    pub(crate) commit: String,
    /// `(added, removed)` of each file the change touched, as git counts lines.
    pub(crate) changed: HashMap<String, (usize, usize)>,
    /// The files git does not track yet.
    pub(crate) untracked: HashSet<String>,
}

impl Before {
    /// How many lines `file` had at the merge base, given the `lines` it has now.
    fn lines_of(&self, file: &str, lines: usize) -> usize {
        if self.untracked.contains(file) {
            return 0;
        }
        match self.changed.get(file) {
            Some(&(added, removed)) => (lines + removed).saturating_sub(added),
            None => lines,
        }
    }
}

/// The most lines a file may grow to.
fn growing_limit(file: &str) -> usize {
    if is_test_file(file) {
        GROWING_TEST_FILE_LINES
    } else {
        GROWING_FILE_LINES
    }
}

/// Reads from git where the change parted from its [`base`] and what it changed since.
///
/// # Errors
///
/// Fails if git cannot find the merge base (no history of the base) or list the
/// changes.
pub(crate) fn before(root: &Path) -> Result<Before> {
    let base = base();
    let commit = git(root, &["merge-base", "HEAD", &base]).with_context(|| {
        let branch = base.trim_start_matches("origin/");
        format!(
            "the ratchet of the lengths reads where this change parted from {base}: \
             fetch its history (`git fetch origin {branch}`; in CI, check out with \
             `fetch-depth: 0`)"
        )
    })?;
    let commit = commit.trim().to_owned();
    let mut diff = vec!["diff", "--numstat", "-z", "--no-renames", &commit, "--"];
    diff.extend(DIRECTORIES);
    let changed = numstat(&git(root, &diff)?)?;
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
        untracked,
    })
}

/// The files of `git diff --numstat -z` with the lines added and removed; a binary
/// file, which has no lines, is left out.
pub(crate) fn numstat(text: &str) -> Result<HashMap<String, (usize, usize)>> {
    let mut changed = HashMap::new();
    for entry in text.split('\0').filter(|entry| !entry.is_empty()) {
        let mut fields = entry.splitn(3, '\t');
        let (Some(added), Some(removed), Some(file)) =
            (fields.next(), fields.next(), fields.next())
        else {
            bail!("a line of git diff --numstat that is none: {entry:?}");
        };
        if added == "-" {
            continue;
        }
        let count = |field: &str| {
            field
                .parse::<usize>()
                .with_context(|| format!("a count of git diff --numstat: {entry:?}"))
        };
        changed.insert(file.to_owned(), (count(added)?, count(removed)?));
    }
    Ok(changed)
}

/// Says each file that grew past what it may: one that was at most its limit at the
/// merge base and is longer than the limit now, or one that was longer and grew.
pub(crate) fn judge(measured: &[Length], before: &Before) -> Vec<String> {
    let mut grown: Vec<String> = measured
        .iter()
        .filter_map(|length| {
            let Subject::File(file) = &length.subject else {
                return None;
            };
            let had = before.lines_of(file, length.lines);
            let limit = growing_limit(file);
            (length.lines > limit.max(had)).then(|| {
                format!(
                    "{file}: {} lines, {had} at {}; a file of at most {limit} lines may not \
                     grow past them, a longer one not at all",
                    length.lines, before.commit,
                )
            })
        })
        .collect();
    grown.sort();
    grown
}

fn git(root: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(root)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout).context("git's output is not UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a change that grew nothing past its limit finds.
    const NONE: [&str; 0] = [];

    fn file(name: &str, lines: usize) -> Length {
        Length {
            subject: Subject::File(name.to_owned()),
            lines,
            at: 1,
        }
    }

    fn before(changed: &[(&str, usize, usize)], untracked: &[&str]) -> Before {
        Before {
            commit: "abc".to_owned(),
            changed: changed
                .iter()
                .map(|&(name, added, removed)| (name.to_owned(), (added, removed)))
                .collect(),
            untracked: untracked.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn grown(measured: &[Length], before: &Before) -> Vec<String> {
        judge(measured, before)
            .into_iter()
            .map(|line| line.split(':').next().unwrap_or_default().to_owned())
            .collect()
    }

    #[test]
    fn a_short_file_grows_to_the_limit_and_no_further() {
        let at_limit = before(&[("crates/a/src/lib.rs", 100, 0)], &[]);
        assert_eq!(grown(&[file("crates/a/src/lib.rs", 500)], &at_limit), NONE);
        let past = before(&[("crates/a/src/lib.rs", 101, 0)], &[]);
        assert_eq!(
            grown(&[file("crates/a/src/lib.rs", 501)], &past),
            ["crates/a/src/lib.rs"]
        );
    }

    #[test]
    fn a_long_file_does_not_grow_and_may_shrink() {
        let grew = before(&[("crates/a/src/long.rs", 3, 2)], &[]);
        assert_eq!(
            grown(&[file("crates/a/src/long.rs", 801)], &grew),
            ["crates/a/src/long.rs"],
            "800 lines before, one more now"
        );
        let same = before(&[("crates/a/src/long.rs", 2, 2)], &[]);
        assert_eq!(grown(&[file("crates/a/src/long.rs", 800)], &same), NONE);
        let shrank = before(&[("crates/a/src/long.rs", 0, 9)], &[]);
        assert_eq!(grown(&[file("crates/a/src/long.rs", 791)], &shrank), NONE);
        let untouched = before(&[], &[]);
        assert_eq!(
            grown(&[file("crates/a/src/long.rs", 900)], &untouched),
            NONE,
            "a file the change did not touch is as it was"
        );
    }

    #[test]
    fn a_new_file_is_one_that_had_no_lines() {
        let added = before(&[("crates/a/src/new.rs", 501, 0)], &[]);
        assert_eq!(
            grown(&[file("crates/a/src/new.rs", 501)], &added),
            ["crates/a/src/new.rs"]
        );
        let untracked = before(&[], &["crates/a/src/new.rs"]);
        assert_eq!(
            grown(&[file("crates/a/src/new.rs", 501)], &untracked),
            ["crates/a/src/new.rs"]
        );
        assert_eq!(grown(&[file("crates/a/src/new.rs", 500)], &untracked), NONE);
    }

    #[test]
    fn a_file_of_tests_grows_to_twice_the_limit() {
        let added = before(&[("crates/a/tests/it.rs", 1000, 0)], &[]);
        assert_eq!(grown(&[file("crates/a/tests/it.rs", 1000)], &added), NONE);
        let past = before(&[("crates/a/src/b/tests.rs", 1001, 0)], &[]);
        assert_eq!(
            grown(&[file("crates/a/src/b/tests.rs", 1001)], &past),
            ["crates/a/src/b/tests.rs"]
        );
    }

    #[test]
    fn numstat_reads_counts_and_leaves_binaries_out() {
        let read = numstat("3\t1\tcrates/a/src/lib.rs\0-\t-\tcrates/a/logo.png\0")
            .expect("the output reads");
        assert_eq!(read.get("crates/a/src/lib.rs"), Some(&(3, 1)));
        assert_eq!(read.len(), 1, "{read:?}");
        assert!(numstat("3\tcrates/a/src/lib.rs\0").is_err());
    }
}

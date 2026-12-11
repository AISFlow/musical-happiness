//! `cargo xtask check`, the step "secrets": what must never reach a public commit.
//!
//! The repository is public, so whatever a commit holds is published. The guard reads
//! every file git lists (tracked, and untracked but not ignored) and the messages and
//! added lines of the commits the change adds, counted from where the lengths ratchet
//! counts ([`Against`]). It refuses committed `.env` files and what [`rules`] and
//! [`network`] match: object-storage keys, private keys, OCI key fingerprints, bearer
//! tokens and secrets set by name, the tokens this server issues, private host names,
//! and addresses outside the private and documentation ranges. A place names the file,
//! the line and the rule, never the value it matched.

mod network;
mod rules;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::Read as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::lengths::ratchet::Against;
use crate::names;

pub(crate) const GUARD: Guard = Guard {
    name: "secrets and infrastructure addresses",
    switch: Switch::On,
    fix: "take the secret, key, .env file or address out (a placeholder, a documentation \
          address, `.env.example`); one a pushed commit holds is published: rotate it",
};

/// What a test of these files holds on purpose, let through in their tests alone
/// (a path that ends in `/` names a directory of test data): Oracle's published
/// request-signing example, keys made for the tests, Amazon SNS's sample messages, the
/// Standard Webhooks test vector, and the addresses the egress and proxy rules are tried
/// with.
const FIXTURES: [(&str, &str); 11] = [
    (
        "crates/server/src/app/mail/provider/testdata/",
        rules::PRIVATE_KEY,
    ),
    (
        "crates/server/src/app/mail/provider/http_signature.rs",
        rules::PRIVATE_KEY,
    ),
    ("crates/server/src/config/mail.rs", rules::OCI_FINGERPRINT),
    (
        "crates/server/tests/api/fake_provider.rs",
        rules::OCI_FINGERPRINT,
    ),
    (
        "crates/server/src/app/mail_events/testdata/",
        rules::NAMED_SECRET,
    ),
    (
        "crates/server/tests/api/mail_events.rs",
        rules::NAMED_SECRET,
    ),
    ("crates/server/src/webhook.rs", rules::WEBHOOK_SECRET),
    ("crates/server/src/egress.rs", network::IPV4),
    ("crates/server/src/egress.rs", network::IPV6),
    ("crates/server/src/app/reader/target.rs", network::IPV4),
    ("crates/server/src/config/trusted_proxies.rs", network::IPV4),
];

/// The bytes read first, to tell a binary file (skipped) from text.
const SNIFF_BYTES: u64 = 8 * 1024;

/// The most threads that read the files.
const MAX_READERS: usize = 8;

/// What starts each commit in the log [`commit_log`] reads.
const RECORD: char = '\u{1e}';

/// The guard's places in the files and in the commits the change adds.
///
/// # Errors
///
/// Fails if git cannot list the files or the commits, or a file cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let root = workspace.root();
    let files = names::tracked_files(root)?;
    let mut found = scan_files(root, &files)?;
    let base = Against::of_environment()
        .and_then(|against| against.commit(root))
        .context("the guard of secrets reads the commits the change adds")?;
    let log = commit_log(root, &base)?;
    let commits = scan_commit_log(&log, &mut found);
    found.sort();
    Ok((format!("{} files, {commits} commits", files.len()), found))
}

/// The places in `files`, read by up to [`MAX_READERS`] threads.
fn scan_files(root: &Path, files: &[String]) -> Result<Vec<Place>> {
    let readers =
        std::thread::available_parallelism().map_or(1, |count| count.get().min(MAX_READERS));
    let chunk = files.len().div_ceil(readers).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| scope.spawn(move || scan_part(root, part)))
            .collect();
        let mut found = Vec::new();
        for worker in workers {
            let part = worker
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
            found.extend(part);
        }
        Ok(found)
    })
}

fn scan_part(root: &Path, files: &[String]) -> Result<Vec<Place>> {
    let mut found = Vec::new();
    for file in files {
        if is_env_file(file) {
            found.push(Place::new(file, 0, "committed .env file"));
        }
        if file == ".gitleaks.toml" {
            continue;
        }
        if let Some(text) =
            read_text(&root.join(file)).with_context(|| format!("reading {file}"))?
        {
            scan_text(file, &text, &mut found);
        }
    }
    Ok(found)
}

/// The text of a file, or `None` for a binary file, one git lists but the checkout
/// lacks (deleted, not staged), and a link (its target is read where it is listed).
fn read_text(path: &Path) -> Result<Option<String>> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let mut file = File::open(path)?;
    file.by_ref().take(SNIFF_BYTES).read_to_end(&mut bytes)?;
    if bytes.contains(&0) {
        return Ok(None);
    }
    file.read_to_end(&mut bytes)?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Whether `path` is a `.env` file: `.env` or `.env.<name>`, except the templates
/// `.env.example`, `.env.sample` and `.env.template`, which hold placeholders.
pub(crate) fn is_env_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    name == ".env"
        || name.strip_prefix(".env.").is_some_and(|kind| {
            !kind.is_empty() && !matches!(kind, "example" | "sample" | "template")
        })
}

/// Where the tests of a file start, if it has any: every line of a file of tests or of
/// test data, the lines from `#[cfg(test)]` on in a Rust source.
fn tests_start(file: &str, text: &str) -> Option<usize> {
    let of_tests = file
        .split('/')
        .any(|part| matches!(part, "tests" | "testdata"))
        || file.ends_with("/tests.rs");
    if of_tests {
        return Some(0);
    }
    if Path::new(file)
        .extension()
        .is_none_or(|extension| extension != "rs")
    {
        return None;
    }
    text.match_indices("#[cfg(test)]")
        .map(|(at, _)| at)
        .find(|&at| {
            text[..at]
                .rsplit('\n')
                .next()
                .is_some_and(|indent| indent.trim().is_empty())
        })
}

/// Whether [`FIXTURES`] lets `what` through in `file`.
fn is_fixture(file: &str, what: &str) -> bool {
    FIXTURES.iter().any(|&(path, label)| {
        let names_file = file == path || (path.ends_with('/') && file.starts_with(path));
        names_file && what.starts_with(label)
    })
}

/// What the rules match in `text`, by the line (from 1) each match is on. A secret set
/// by name is not named on a line where another rule named one.
fn scan(text: &str) -> Vec<(usize, usize, String)> {
    let mut hits = Vec::new();
    rules::check(text, &mut hits);
    network::check(text, &mut hits);
    if hits.is_empty() {
        return Vec::new();
    }
    hits.sort();
    let mut line = 1;
    let mut counted = 0;
    let mut found: Vec<(usize, usize, String)> = Vec::with_capacity(hits.len());
    for (at, what) in hits {
        line += text[counted..at].matches('\n').count();
        counted = at;
        found.push((line, at, what));
    }
    let named_otherwise: Vec<usize> = found
        .iter()
        .filter(|(_, _, what)| !what.starts_with(rules::NAMED_SECRET))
        .map(|&(line, _, _)| line)
        .collect();
    found.retain(|(line, _, what)| {
        !(what.starts_with(rules::NAMED_SECRET) && named_otherwise.contains(line))
    });
    found
}

/// Scans `text`, a file at `file`, into `found`.
pub(crate) fn scan_text(file: &str, text: &str, found: &mut Vec<Place>) {
    let hits = scan(text);
    if hits.is_empty() {
        return;
    }
    let tests = tests_start(file, text);
    for (line, at, what) in hits {
        let in_tests = tests.is_some_and(|start| at >= start);
        if !(in_tests && is_fixture(file, &what)) {
            found.push(Place::new(file, line, what));
        }
    }
}

/// The messages and patches of the commits from `base` to HEAD, each after a
/// [`RECORD`].
fn commit_log(root: &Path, base: &str) -> Result<String> {
    let range = format!("{base}..HEAD");
    let output = Command::new("git")
        .args([
            "-c",
            "core.quotePath=false",
            "log",
            &range,
            "--no-color",
            "--no-ext-diff",
            "--no-renames",
            "--unified=0",
            "--patch",
            "--format=%x1e%h%n%B",
        ])
        .current_dir(root)
        .output()
        .context("running git log")?;
    if !output.status.success() {
        bail!(
            "git log {range} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    // A commit may add a file in another encoding: it is read as the files are.
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Scans a log as [`commit_log`] reads it into `found`: each commit's message, the
/// `.env` files it adds and its added lines. Returns how many commits it read.
pub(crate) fn scan_commit_log(log: &str, found: &mut Vec<Place>) -> usize {
    let mut commits = 0;
    for commit in log.split(RECORD).filter(|commit| !commit.trim().is_empty()) {
        commits += 1;
        let (hash, rest) = commit.split_once('\n').unwrap_or((commit, ""));
        let (message, patch) = rest
            .find("diff --git ")
            .map_or((rest, ""), |at| rest.split_at(at));
        let place = format!("commit {hash}");
        for (_, _, what) in scan(message) {
            found.push(Place::new(&place, 0, what));
        }
        for file_patch in patch.split("diff --git ").filter(|part| !part.is_empty()) {
            scan_file_patch(&place, file_patch, found);
        }
    }
    commits
}

/// The added lines of one file's patch in a commit, at the lines they are added at.
fn scan_file_patch(commit: &str, patch: &str, found: &mut Vec<Place>) {
    let mut file = "";
    let mut added = String::new();
    let mut numbers = Vec::new();
    let mut next_number = 0;
    for line in patch.lines() {
        if let Some(path) = line.strip_prefix("+++ b/") {
            file = path;
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            next_number = added_from(hunk);
        } else if let Some(text) = line.strip_prefix('+')
            && !line.starts_with("+++ ")
        {
            added.push_str(text);
            added.push('\n');
            numbers.push(next_number);
            next_number += 1;
        }
    }
    let place = format!("{commit} {file}");
    if is_env_file(file) {
        found.push(Place::new(&place, 0, "committed .env file"));
    }
    if file.is_empty() || file == ".gitleaks.toml" {
        return;
    }
    for (line, _, what) in scan(&added) {
        if !is_fixture(file, &what) {
            found.push(Place::new(&place, numbers[line - 1], what));
        }
    }
}

/// The first line a hunk adds, from its header (`-12,0 +13,2 @@`); 0, which names no
/// line, if git wrote none.
fn added_from(hunk: &str) -> usize {
    hunk.split_whitespace()
        .find_map(|range| range.strip_prefix('+'))
        .and_then(|range| range.split(',').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or(0)
}

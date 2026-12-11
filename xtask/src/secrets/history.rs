//! The commits a change adds: their messages, the files they add or change, and the
//! lines each adds against its first parent, a merge's included (what resolving it
//! added, and what it brings in from the other side). Each comes from git's structured
//! output: the messages and the paths NUL-delimited, the patches cut at their headers
//! only outside the lines their hunks count.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

use super::{MAX_TEXT_BYTES, is_env_file, scan_into, text_of};
use crate::guard::Place;

/// The digits of a commit's hash a place shows.
const SHOWN_HASH: usize = 12;

/// What git writes for the side of a change that has no blob.
const NO_BLOB: &str = "0000000000000000000000000000000000000000";

/// A file a commit adds or changes: its blobs before and after, and its path.
struct Change {
    old: String,
    new: String,
    path: String,
}

/// The places in the commits from `base` to HEAD, and how many commits it read.
///
/// # Errors
///
/// Fails if git cannot read the commits, or one is larger than the guard reads.
pub(super) fn scan_history(root: &Path, base: &str) -> Result<(usize, Vec<Place>)> {
    let range = format!("{base}..HEAD");
    let mut found = Vec::new();
    let mut commits = 0;
    records(root, &["log", "-z", "--format=%H%n%B", &range], |record| {
        let text = String::from_utf8_lossy(record);
        let (hash, message) = text.split_once('\n').unwrap_or((&text, ""));
        if !hash.is_empty() {
            commits += 1;
            scan_into("", &format!("commit {}", shown(hash)), message, &mut found);
        }
        Ok(())
    })?;
    let mut changes = changes(root, &range)?;
    for (hash, files) in &changes {
        for change in files.iter().filter(|change| change.new != NO_BLOB) {
            if is_env_file(&change.path) {
                let place = format!("commit {} {}", shown(hash), change.path);
                found.push(Place::new(&place, 0, "committed .env file"));
            }
        }
    }
    let patch_args = [
        "log",
        "--format=%x00%H",
        "--diff-merges=first-parent",
        "--no-renames",
        "--full-index",
        "--no-color",
        "--no-ext-diff",
        "--unified=0",
        "--patch",
        &range,
    ];
    records(root, &patch_args, |record| {
        let text = String::from_utf8_lossy(record);
        let (hash, patch) = text.split_once('\n').unwrap_or((&text, ""));
        let files = changes.get_mut(hash).map_or_else(Vec::new, std::mem::take);
        scan_patch(root, hash, patch, files, &mut found)
    })?;
    Ok((commits, found))
}

fn shown(hash: &str) -> &str {
    hash.get(..SHOWN_HASH).unwrap_or(hash)
}

/// The files each commit of `range` adds or changes against its first parent, by the
/// commit's hash.
fn changes(root: &Path, range: &str) -> Result<HashMap<String, Vec<Change>>> {
    let args = [
        "log",
        "-z",
        "--format=%x01%H",
        "--diff-merges=first-parent",
        "--no-renames",
        "--raw",
        "--no-abbrev",
        range,
    ];
    let mut changes: HashMap<String, Vec<Change>> = HashMap::new();
    let mut commit = String::new();
    let mut header: Option<String> = None;
    records(root, &args, |field| {
        let field = String::from_utf8_lossy(field);
        let field = field.trim_start_matches('\n');
        if let Some(hash) = field.strip_prefix('\u{1}') {
            hash.clone_into(&mut commit);
        } else if let Some(raw) = header.take() {
            // `:<mode> <mode> <blob> <blob> <status>`, then the path.
            let parts: Vec<&str> = raw.split(' ').collect();
            let [_, _, old, new, _] = parts[..] else {
                bail!("git log --raw wrote {raw:?}");
            };
            changes.entry(commit.clone()).or_default().push(Change {
                old: old.to_owned(),
                new: new.to_owned(),
                path: field.to_owned(),
            });
        } else if field.starts_with(':') {
            header = Some(field.to_owned());
        }
        Ok(())
    })?;
    Ok(changes)
}

/// Runs git in `root` and hands `each` what it writes, one NUL-delimited record at a
/// time, none larger than [`MAX_TEXT_BYTES`].
fn records(root: &Path, args: &[&str], mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let mut child = Command::new("git")
        .args(["-c", "log.showSignature=false"])
        .args(args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    let stdout = child.stdout.take().context("git's output")?;
    let mut reader = BufReader::new(stdout);
    let mut record = Vec::new();
    let read = loop {
        record.clear();
        let limit = MAX_TEXT_BYTES + 1;
        match std::io::Read::take(std::io::Read::by_ref(&mut reader), limit)
            .read_until(0, &mut record)
        {
            Ok(0) => break Ok(()),
            Ok(_) if record.last() != Some(&0) && u64::try_from(record.len())? >= limit => {
                break Err(anyhow::anyhow!(
                    "git {} wrote a record larger than {} MiB, which the guard does not read",
                    args.join(" "),
                    MAX_TEXT_BYTES >> 20
                ));
            }
            Ok(_) => {
                if record.last() == Some(&0) {
                    record.pop();
                }
                if let Err(error) = each(&record) {
                    break Err(error);
                }
            }
            Err(error) => break Err(error.into()),
        }
    };
    if read.is_err() {
        child.kill().context("stopping git")?;
    }
    let status = child.wait().context("waiting for git")?;
    read?;
    if !status.success() {
        bail!("git {} failed: {status}", args.join(" "));
    }
    Ok(())
}

/// A file's section of a patch: its blobs, and the lines it adds with their numbers.
#[derive(Default)]
struct Section {
    blobs: Option<(String, String)>,
    binary: bool,
    added: String,
    numbers: Vec<usize>,
}

/// Scans the lines one commit's patch adds, each file's against its path in `files`.
fn scan_patch(
    root: &Path,
    hash: &str,
    patch: &str,
    mut files: Vec<Change>,
    found: &mut Vec<Place>,
) -> Result<()> {
    let mut section: Option<Section> = None;
    // Lines the current hunk has yet to show: of the old file, and of the new.
    let (mut old_left, mut new_left, mut next) = (0_usize, 0_usize, 0_usize);
    for line in patch.split('\n') {
        if (old_left > 0 || new_left > 0)
            && let Some(current) = section.as_mut()
        {
            match line.as_bytes().first() {
                Some(b'+') => {
                    current.added.push_str(&line[1..]);
                    current.added.push('\n');
                    current.numbers.push(next);
                    new_left = new_left.saturating_sub(1);
                    next += 1;
                }
                Some(b'-') => old_left = old_left.saturating_sub(1),
                Some(b' ') => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    next += 1;
                }
                Some(b'\\') => {}
                _ => bail!("commit {hash}: a hunk ends early at {line:?}"),
            }
            continue;
        }
        if line.starts_with("diff --git ") {
            if let Some(done) = section.replace(Section::default()) {
                finish(root, hash, done, &mut files, found)?;
            }
        } else if let Some(current) = section.as_mut() {
            if let Some(blobs) = line.strip_prefix("index ") {
                let blobs = blobs.split(' ').next().unwrap_or(blobs);
                current.blobs = blobs
                    .split_once("..")
                    .map(|(old, new)| (old.to_owned(), new.to_owned()));
            } else if line.starts_with("Binary files ") {
                current.binary = true;
            } else if let Some(hunk) = line.strip_prefix("@@ ") {
                (old_left, new_left, next) = hunk_counts(hunk)
                    .with_context(|| format!("commit {hash}: the hunk header {line:?}"))?;
            }
        }
    }
    if let Some(done) = section {
        finish(root, hash, done, &mut files, found)?;
    }
    Ok(())
}

/// The lines a hunk shows of the old file and of the new, and where its new lines
/// start, from its header (`-12,0 +13,2 @@`; a count left out is 1).
fn hunk_counts(hunk: &str) -> Option<(usize, usize, usize)> {
    let mut ranges = hunk.split(' ');
    let count = |range: &str| -> Option<(usize, usize)> {
        let (start, count) = range.split_once(',').unwrap_or((range, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    let (_, old) = count(ranges.next()?.strip_prefix('-')?)?;
    let (start, new) = count(ranges.next()?.strip_prefix('+')?)?;
    Some((old, new, start))
}

/// Scans a file's section against the path [`changes`] read for its blobs.
fn finish(
    root: &Path,
    hash: &str,
    section: Section,
    files: &mut Vec<Change>,
    found: &mut Vec<Place>,
) -> Result<()> {
    let Some((old, new)) = section.blobs else {
        // A change of mode alone: no content.
        return Ok(());
    };
    let Some(index) = files
        .iter()
        .position(|change| change.old == old && change.new == new)
    else {
        bail!("commit {hash}: no path for the change {old}..{new}");
    };
    let change = files.swap_remove(index);
    let place = format!("commit {} {}", shown(hash), change.path);
    if section.binary {
        if new != NO_BLOB
            && let Some(text) = text_of(&blob(root, &new)?)
        {
            scan_into(&change.path, &place, &text, found);
        }
        return Ok(());
    }
    let mut hits = Vec::new();
    scan_into(&change.path, &place, &section.added, &mut hits);
    for mut place in hits {
        let at = place.line.checked_sub(1);
        place.line = at
            .and_then(|at| section.numbers.get(at))
            .copied()
            .unwrap_or(0);
        found.push(place);
    }
    Ok(())
}

/// A blob's bytes, for the rare file git takes for binary (one in UTF-16).
fn blob(root: &Path, id: &str) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .args(["cat-file", "blob", id])
        .current_dir(root)
        .output()
        .context("running git cat-file")?;
    if !output.status.success() {
        bail!("git cat-file blob {id} failed: {}", output.status);
    }
    Ok(output.stdout)
}

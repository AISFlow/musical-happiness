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

mod fixtures;
mod history;
mod named;
mod network;
pub(crate) mod rules;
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
use history::scan_history;
use named::Syntax;

pub(crate) const GUARD: Guard = Guard {
    name: "secrets and infrastructure addresses",
    switch: Switch::On,
    fix: "take the secret, key, .env file or address out (a placeholder, a documentation \
          address, `.env.example`); one a pushed commit holds is published: rotate it",
};

/// The bytes read first, to tell a binary file (skipped) from text.
const SNIFF_BYTES: u64 = 8 * 1024;

/// The largest file, staged blob or commit the guard reads; a larger one fails the
/// check, so that nothing passes unread.
const MAX_TEXT_BYTES: u64 = 64 << 20;

/// The most threads that read the files.
const MAX_READERS: usize = 8;

/// The guard's places in the files, in what is staged, and in the commits the change
/// adds.
///
/// # Errors
///
/// Fails if git cannot list the files or the commits, or one cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let root = workspace.root();
    let (files, mut found) = scan_workspace(root)?;
    let base = Against::of_environment()
        .and_then(|against| against.commit(root))
        .context("the guard of secrets reads the commits the change adds")?;
    let (commits, history) = scan_history(root, &base)?;
    found.extend(history);
    found.sort();
    Ok((format!("{files} files, {commits} commits"), found))
}

/// The places in the files git lists in `root` and in what the index holds where the
/// checkout differs from it, and how many files it read.
fn scan_workspace(root: &Path) -> Result<(usize, Vec<Place>)> {
    let files = names::tracked_files(root)?;
    let mut found = scan_files(root, &files)?;
    scan_staged(root, &mut found)?;
    Ok((files.len(), found))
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
        if let Some(text) =
            read_text(&root.join(file)).with_context(|| format!("reading {file}"))?
        {
            scan_text(file, &text, &mut found);
        }
    }
    Ok(found)
}

/// What `git commit` would record where the checkout differs from the index: each such
/// file's staged blob, named `<file> (staged)`.
fn scan_staged(root: &Path, found: &mut Vec<Place>) -> Result<()> {
    let listing = git(root, &["diff-files", "-z", "--no-abbrev"])?;
    let mut fields = listing.split(|&byte| byte == 0);
    while let Some(header) = fields.next().filter(|header| !header.is_empty()) {
        let header = String::from_utf8_lossy(header);
        let path = fields.next().context("git diff-files wrote no path")?;
        let path = String::from_utf8_lossy(path);
        // `:<mode> <mode> <staged blob> <checkout blob> <status>`.
        let parts: Vec<&str> = header.split(' ').collect();
        let [mode, _, staged, _, _] = parts[..] else {
            bail!("git diff-files wrote {header:?}");
        };
        if !mode.starts_with(":100") {
            continue;
        }
        let bytes = git(root, &["cat-file", "blob", staged])?;
        let checkout = std::fs::read(root.join(&*path)).ok();
        if checkout.as_deref() == Some(&bytes[..]) {
            continue;
        }
        if let Some(text) = text_of(&bytes) {
            scan_into(&path, &format!("{path} (staged)"), &text, found);
        }
    }
    Ok(())
}

/// What git writes for `args` in `root`.
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("running git {}", args.join(" ")))?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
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
    if text_of(&bytes).is_none() {
        return Ok(None);
    }
    if metadata.len() > MAX_TEXT_BYTES {
        bail!(
            "{} MiB of text: larger than the guard reads ({} MiB)",
            metadata.len() >> 20,
            MAX_TEXT_BYTES >> 20
        );
    }
    file.read_to_end(&mut bytes)?;
    Ok(text_of(&bytes))
}

/// The text `bytes` write: UTF-16 after its byte-order mark, UTF-8 (lossy) otherwise,
/// and `None` for binary data (a NUL in the first bytes).
fn text_of(bytes: &[u8]) -> Option<String> {
    let utf16 = |rest: &[u8], from: fn([u8; 2]) -> u16| {
        let units = rest.as_chunks::<2>().0.iter().map(|&pair| from(pair));
        char::decode_utf16(units)
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match bytes {
        [0xff, 0xfe, rest @ ..] => Some(utf16(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => Some(utf16(rest, u16::from_be_bytes)),
        _ if bytes[..bytes.len().min(8 * 1024)].contains(&0) => None,
        _ => Some(String::from_utf8_lossy(bytes).into_owned()),
    }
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

/// What the rules match in `text`, a file at `file` (empty for a commit's message), by
/// the line (from 1) each match is on, and the value it matched. A secret set by name
/// is not named on a line where another rule named one.
fn scan(file: &str, text: &str) -> Vec<(usize, rules::Hit)> {
    let mut hits = Vec::new();
    rules::check(text, Syntax::of(file), &mut hits);
    network::check(text, &mut hits);
    if hits.is_empty() {
        return Vec::new();
    }
    hits.sort_by_key(|hit| hit.at);
    let mut line = 1;
    let mut counted = 0;
    let mut found = Vec::with_capacity(hits.len());
    for hit in hits {
        line += text[counted..hit.at].matches('\n').count();
        counted = hit.at;
        found.push((line, hit));
    }
    let named_otherwise: Vec<usize> = found
        .iter()
        .filter(|(_, hit)| !hit.what.starts_with(rules::NAMED_SECRET))
        .map(|&(line, _)| line)
        .collect();
    found.retain(|(line, hit)| {
        !(hit.what.starts_with(rules::NAMED_SECRET) && named_otherwise.contains(line))
    });
    found
}

/// Scans `text`, a file at `file`, into `found`.
pub(crate) fn scan_text(file: &str, text: &str, found: &mut Vec<Place>) {
    scan_into(file, file, text, found);
}

/// Scans `text`, the file at `file` or a commit's message (`file` empty), into `found`
/// as places of `place`. A value [`fixtures`] knows for its file and rule passes.
fn scan_into(file: &str, place: &str, text: &str, found: &mut Vec<Place>) {
    for (line, hit) in scan(file, text) {
        if !fixtures::lets_through(file, &hit.what, &text[hit.value.clone()]) {
            found.push(Place::new(place, line, hit.what));
        }
    }
}

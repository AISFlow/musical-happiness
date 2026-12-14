//! Third-party notice checks for the server binary:
//!
//! - Once any package links `fvoci-analyzer` (outside tests), both `NOTICE` and
//!   `about.hbs` carry the Korean dictionary's Apache-2.0 notice (`mecab-ko-dic`).
//! - Every third-party normal dependency of `fvoci-server` appears in `NOTICE` so
//!   dependency changes cannot drift past license notice generation silently.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::steps;

/// What only the dictionary's notice says (`crates/analyzer/dictionary/NOTICE.txt`).
const DICTIONARY: &str = "mecab-ko-dic-2.1.1-20180720";

/// Runs `cargo tree` with `args` in `root` and returns its UTF-8 stdout.
fn cargo_tree(root: &Path, cargo: &OsStr, args: &[&str]) -> Result<String> {
    let output = Command::new(cargo)
        .arg("tree")
        .args(args)
        .current_dir(root)
        .output()
        .context("starting `cargo tree`")?;
    if !output.status.success() {
        bail!("`cargo tree` ended with {}", output.status);
    }
    String::from_utf8(output.stdout).context("reading `cargo tree`")
}

/// The packages of `cargo tree --invert` that link the analyzer, other than itself.
fn holders(tree: &str) -> Vec<&str> {
    let mut holders: Vec<&str> = tree
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| *name != "fvoci-analyzer")
        .collect();
    holders.sort_unstable();
    holders.dedup();
    holders
}

/// Parses one `cargo tree --prefix none --format {p}` line into a third-party
/// `(name, version)` pair, skipping blank lines and workspace path crates.
fn parse_tree_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    let (name, rest) = line.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    let (raw_version, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let version = raw_version.strip_prefix('v').unwrap_or(raw_version);
    if version.is_empty() {
        return None;
    }
    let mut source = tail.trim();
    if let Some(before) = source.strip_suffix("(*)") {
        source = before.trim_end();
    }
    if let Some(before) = source.strip_suffix("(proc-macro)") {
        source = before.trim_end();
    }
    if let Some(inner) = source
        .strip_prefix('(')
        .and_then(|value| value.strip_suffix(')'))
        && !inner.contains("://")
    {
        return None;
    }
    Some((name, version))
}

/// Third-party `(name, version)` pairs resolved by `cargo tree --prefix none --format {p}`.
fn third_party_crates(tree: &str) -> BTreeSet<(&str, &str)> {
    tree.lines().filter_map(parse_tree_line).collect()
}

/// `(name, version)` pairs listed under `Used by:` blocks in `NOTICE`.
fn noticed_crates(notice: &str) -> BTreeSet<(&str, &str)> {
    let mut crates = BTreeSet::new();
    let mut in_used_by = false;
    for line in notice.lines() {
        if line == "Used by:" {
            in_used_by = true;
            continue;
        }
        if !in_used_by {
            continue;
        }
        let Some(entry) = line.strip_prefix("  ") else {
            in_used_by = false;
            continue;
        };
        if entry.starts_with(char::is_whitespace) {
            in_used_by = false;
            continue;
        }
        let mut parts = entry.split_whitespace();
        if let (Some(name), Some(version)) = (parts.next(), parts.next())
            && version.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            crates.insert((name, version));
        }
    }
    crates
}

/// Third-party crates from `tree` absent from `NOTICE`'s `Used by:` lists.
fn missing_from_notice<'src>(tree: &'src str, notice: &'src str) -> Vec<(&'src str, &'src str)> {
    let noticed = noticed_crates(notice);
    third_party_crates(tree)
        .into_iter()
        .filter(|crate_id| !noticed.contains(crate_id))
        .collect()
}

/// Verifies `NOTICE` and `about.hbs` carry the dictionary notice whenever `fvoci-analyzer`
/// is linked into another workspace crate.
fn check_dictionary_notice(
    root: &Path,
    cargo: &OsStr,
    notice: &str,
    about_hbs: &str,
) -> Result<()> {
    let tree = cargo_tree(
        root,
        cargo,
        &[
            "--workspace",
            "--locked",
            "--edges",
            "normal",
            "--invert",
            "fvoci-analyzer",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
    )?;
    let holders = holders(&tree);
    for (file, text) in [("NOTICE", notice), ("about.hbs", about_hbs)] {
        if !holders.is_empty() && !text.contains(DICTIONARY) {
            steps::say(&format!(
                "    {} links fvoci-analyzer: {file} lacks its dictionary's notice ({DICTIONARY})",
                holders.join(", ")
            ));
            bail!("{file} lacks the notice of a dictionary a binary holds");
        }
    }
    steps::say("    the dictionary's notice goes where the analyzer is linked");
    Ok(())
}

/// Verifies every third-party normal dependency of `fvoci-server` is listed in `NOTICE`.
fn check_server_crates(root: &Path, cargo: &OsStr, notice: &str) -> Result<()> {
    let tree = cargo_tree(
        root,
        cargo,
        &[
            "--locked",
            "-p",
            "fvoci-server",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
    )?;
    let expected = third_party_crates(&tree);
    if expected.is_empty() {
        bail!("`cargo tree` returned no third-party crates for fvoci-server");
    }
    let missing = missing_from_notice(&tree, notice);
    if !missing.is_empty() {
        let names: Vec<String> = missing
            .iter()
            .map(|(name, version)| format!("{name} {version}"))
            .collect();
        steps::say(&format!(
            "    NOTICE is missing {} third-party crate(s) of fvoci-server: {}",
            missing.len(),
            names.join(", ")
        ));
        steps::say(
            "    regenerate with `cargo about generate --manifest-path crates/server/Cargo.toml -o NOTICE about.hbs`",
        );
        bail!(
            "NOTICE is missing {} third-party crate(s) of fvoci-server",
            missing.len()
        );
    }
    steps::say(&format!(
        "    NOTICE lists all {} third-party crates of fvoci-server",
        expected.len()
    ));
    Ok(())
}

/// Runs the third-party notice checks for the server binary.
///
/// # Errors
///
/// Fails if `cargo tree` fails, `NOTICE` or `about.hbs` cannot be read, the dictionary
/// notice is absent, or a third-party normal dependency of `fvoci-server` is missing from
/// `NOTICE`.
pub(crate) fn run(root: &Path, cargo: &OsStr) -> Result<()> {
    let notice = std::fs::read_to_string(root.join("NOTICE")).context("reading NOTICE")?;
    let about_hbs = std::fs::read_to_string(root.join("about.hbs")).context("reading about.hbs")?;
    let dictionary = check_dictionary_notice(root, cargo, &notice, &about_hbs);
    let crates = check_server_crates(root, cargo, &notice);
    dictionary.and(crates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packages_that_link_the_analyzer_are_those_above_it() {
        let alone = "fvoci-analyzer v0.1.0 (/w/crates/analyzer)\n";
        assert_eq!(holders(alone), Vec::<&str>::new());
        let tree = "fvoci-analyzer v0.1.0 (/w/crates/analyzer)\n\
                    fvoci-store v0.1.0 (/w/crates/store)\n\
                    fvoci-server v0.1.0 (/w/crates/server)\n\
                    fvoci-server v0.1.0 (/w/crates/server) (*)\n";
        assert_eq!(holders(tree), ["fvoci-server", "fvoci-store"]);
    }

    #[test]
    fn third_party_crates_skips_workspace_paths_and_strips_markers() {
        let tree = "fvoci-server v0.1.0 (/w/my repo/crates/server)\n\
                    fvoci-model v0.1.0 (/w/my repo/crates/model) (*)\n\
                    fvoci-macro v0.1.0 (/w/crates/macro) (proc-macro) (*)\n\
                    anyhow v1.0.105\n\
                    anyhow v1.0.105 (*)\n\
                    serde_derive v1.0.230 (proc-macro)\n\
                    async-trait v0.1.92 (proc-macro) (*)\n\
                    git-crate v0.2.0 (https://github.com/example/git-crate#abc123)\n";
        let got: Vec<(&str, &str)> = third_party_crates(tree).into_iter().collect();
        assert_eq!(
            got,
            [
                ("anyhow", "1.0.105"),
                ("async-trait", "0.1.92"),
                ("git-crate", "0.2.0"),
                ("serde_derive", "1.0.230"),
            ]
        );
    }

    #[test]
    fn missing_from_notice_detects_absent_and_stale_versions() {
        let tree = "fvoci-server v0.1.0 (/w/crates/server)\n\
                    anyhow v1.0.105\n\
                    parking_lot v0.12.5\n\
                    parking_lot v0.13.0\n\
                    object_store v0.14.3\n";
        let complete = "Used by:\n\
                        \x20\x20anyhow 1.0.105 (https://github.com/dtolnay/anyhow)\n\
                        \x20\x20parking_lot 0.12.5 (https://github.com/Amanieu/parking_lot)\n\
                        \x20\x20parking_lot 0.13.0 (https://github.com/Amanieu/parking_lot)\n\
                        \n\
                        Used by:\n\
                        \x20\x20object_store 0.14.3\n";
        assert_eq!(
            missing_from_notice(tree, complete),
            Vec::<(&str, &str)>::new(),
            "complete NOTICE should report no missing crates"
        );

        let drifted = "Used by:\n\
                       \x20\x20anyhow 1.0.105 (https://github.com/dtolnay/anyhow)\n\
                       \x20\x20parking_lot 0.12.5\n\
                       \x20\x20object_store 0.14.2\n";
        assert_eq!(
            missing_from_notice(tree, drifted),
            [("object_store", "0.14.3"), ("parking_lot", "0.13.0")],
            "drifted NOTICE should report missing and stale crate versions"
        );
    }
}

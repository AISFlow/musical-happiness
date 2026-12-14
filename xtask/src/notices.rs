//! Third-party notice checks for the server binary:
//!
//! - Once any package links `fvoci-analyzer` (outside tests), both `NOTICE` and
//!   `about.hbs` carry the Korean dictionary's Apache-2.0 notice (`mecab-ko-dic`).
//! - Every third-party normal dependency of `fvoci-server` appears in `NOTICE` so
//!   dependency changes cannot drift past license notice generation silently.
//! - Whenever `object_store` is a normal dependency of `fvoci-server`, both `NOTICE`
//!   and `about.hbs` carry its bundled `humantime` attribution (`chronotope/humantime`).
//! - `NOTICE` uses LF line endings only (no `\r` / CRLF bytes).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::steps;

/// What only the dictionary's notice says (`crates/analyzer/dictionary/NOTICE.txt`).
const DICTIONARY: &str = "mecab-ko-dic-2.1.1-20180720";

/// Upstream `object_store` `NOTICE.txt` attribution for its bundled `humantime` code.
const OBJECT_STORE_HUMANTIME: &str = "chronotope/humantime";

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

/// Notice files lacking [`OBJECT_STORE_HUMANTIME`] when `object_store` is in `tree`.
fn missing_humantime_files(tree: &str, notice: &str, about_hbs: &str) -> Vec<&'static str> {
    let uses_object_store = third_party_crates(tree)
        .iter()
        .any(|(name, _)| *name == "object_store");
    if !uses_object_store {
        return Vec::new();
    }
    [("NOTICE", notice), ("about.hbs", about_hbs)]
        .into_iter()
        .filter_map(|(file, text)| (!text.contains(OBJECT_STORE_HUMANTIME)).then_some(file))
        .collect()
}

/// Number of carriage return (`\r`) bytes in `notice`.
fn carriage_return_count(notice: &str) -> usize {
    notice.bytes().filter(|&byte| byte == b'\r').count()
}

/// Verifies `notice` contains zero carriage return (`\r`) bytes without writing to stdout.
fn verify_notice_lf_only(notice: &str) -> Result<()> {
    let cr_count = carriage_return_count(notice);
    if cr_count > 0 {
        bail!(
            "NOTICE contains {cr_count} carriage return (CR / CRLF) byte(s); \
             cargo-about preserves CRLF from upstream license files — strip them with \
             `tr -d '\\r' < NOTICE > NOTICE.lf && mv NOTICE.lf NOTICE`"
        );
    }
    Ok(())
}

/// Verifies `NOTICE` uses LF line endings only (no CR / CRLF bytes).
fn check_notice_lf_only(notice: &str) -> Result<()> {
    if let Err(error) = verify_notice_lf_only(notice) {
        steps::say(&format!("    {error}"));
        return Err(error);
    }
    steps::say("    NOTICE uses LF line endings only");
    Ok(())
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

/// Resolves `fvoci-server`'s normal dependency tree via `cargo tree`.
fn server_normal_tree(root: &Path, cargo: &OsStr) -> Result<String> {
    cargo_tree(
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
    )
}

/// Verifies every third-party normal dependency of `fvoci-server` is listed in `NOTICE`.
fn check_server_crates(tree: &str, notice: &str) -> Result<()> {
    let expected = third_party_crates(tree);
    if expected.is_empty() {
        bail!("`cargo tree` returned no third-party crates for fvoci-server");
    }
    let missing = missing_from_notice(tree, notice);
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

/// Verifies `NOTICE` and `about.hbs` carry `object_store`'s bundled `humantime`
/// attribution whenever `object_store` is in `tree`, without writing to stdout.
fn verify_humantime_attribution(tree: &str, notice: &str, about_hbs: &str) -> Result<()> {
    let missing = missing_humantime_files(tree, notice, about_hbs);
    if !missing.is_empty() {
        bail!(
            "fvoci-server depends on object_store: {} lack(s) its bundled humantime attribution ({OBJECT_STORE_HUMANTIME})",
            missing.join(", ")
        );
    }
    Ok(())
}

/// Verifies `NOTICE` and `about.hbs` carry `object_store`'s bundled `humantime`
/// attribution whenever `object_store` is in `fvoci-server`'s normal dependency tree.
fn check_humantime_attribution(tree: &str, notice: &str, about_hbs: &str) -> Result<()> {
    if let Err(error) = verify_humantime_attribution(tree, notice, about_hbs) {
        steps::say(&format!("    {error}"));
        return Err(error);
    }
    steps::say(
        "    object_store's bundled humantime attribution goes where object_store is linked",
    );
    Ok(())
}

/// Runs the third-party notice checks for the server binary.
///
/// # Errors
///
/// Fails if `cargo tree` fails, `NOTICE` or `about.hbs` cannot be read, `NOTICE` contains
/// carriage returns, the dictionary or `object_store` `humantime` attribution is absent,
/// or a third-party normal dependency of `fvoci-server` is missing from `NOTICE`.
pub(crate) fn run(root: &Path, cargo: &OsStr) -> Result<()> {
    let notice = std::fs::read_to_string(root.join("NOTICE")).context("reading NOTICE")?;
    let about_hbs = std::fs::read_to_string(root.join("about.hbs")).context("reading about.hbs")?;
    let dictionary = check_dictionary_notice(root, cargo, &notice, &about_hbs);
    let lf_only = check_notice_lf_only(&notice);
    let server = match server_normal_tree(root, cargo) {
        Ok(tree) => {
            let crates = check_server_crates(&tree, &notice);
            let humantime = check_humantime_attribution(&tree, &notice, &about_hbs);
            crates.and(humantime)
        }
        Err(error) => Err(error),
    };
    dictionary.and(lf_only).and(server)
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

    #[test]
    fn humantime_attribution_is_enforced_when_object_store_is_linked() {
        let with_object_store = "fvoci-server v0.1.0 (/w/crates/server)\n\
                                 object_store v0.14.3\n";
        let without_object_store = "fvoci-server v0.1.0 (/w/crates/server)\n\
                                    anyhow v1.0.105\n\
                                    object_store_extra v0.1.0\n";
        let with_notice = "https://github.com/chronotope/humantime\n";
        let empty = "";

        assert_eq!(
            missing_humantime_files(with_object_store, with_notice, with_notice),
            Vec::<&str>::new(),
            "both NOTICE and about.hbs carrying humantime attribution should pass"
        );
        assert!(
            verify_humantime_attribution(with_object_store, with_notice, with_notice).is_ok(),
            "verify_humantime_attribution should succeed when both files carry attribution"
        );

        assert_eq!(
            missing_humantime_files(with_object_store, empty, with_notice),
            ["NOTICE"],
            "missing attribution in NOTICE should be caught"
        );
        assert_eq!(
            missing_humantime_files(with_object_store, with_notice, empty),
            ["about.hbs"],
            "missing attribution in about.hbs should be caught"
        );
        assert_eq!(
            missing_humantime_files(with_object_store, empty, empty),
            ["NOTICE", "about.hbs"],
            "missing attribution in both files should report both"
        );
        let err = verify_humantime_attribution(with_object_store, empty, with_notice)
            .expect_err("missing NOTICE attribution must fail");
        assert!(
            err.to_string().contains(OBJECT_STORE_HUMANTIME),
            "error should cite {OBJECT_STORE_HUMANTIME}: {err:#}"
        );

        assert_eq!(
            missing_humantime_files(without_object_store, empty, empty),
            Vec::<&str>::new(),
            "without object_store in the dependency tree, humantime attribution is not required"
        );
        assert!(
            verify_humantime_attribution(without_object_store, empty, empty).is_ok(),
            "without object_store, verify_humantime_attribution should succeed"
        );
    }

    #[test]
    fn notice_lf_only_rejects_cr_and_crlf_bytes() {
        assert!(
            verify_notice_lf_only("line 1\nline 2\n").is_ok(),
            "LF-only NOTICE should pass"
        );

        let crlf_err =
            verify_notice_lf_only("line 1\r\nline 2\n").expect_err("CRLF NOTICE must be rejected");
        assert!(
            crlf_err.to_string().contains("1 carriage return")
                && crlf_err.to_string().contains("tr -d '\\r'"),
            "CRLF error should report count and tr hint: {crlf_err:#}"
        );

        let mixed_err = verify_notice_lf_only("line 1\rline 2\r\n")
            .expect_err("lone CR and CRLF bytes must both be counted");
        assert!(
            mixed_err.to_string().contains("2 carriage return"),
            "mixed CR error should count every CR byte: {mixed_err:#}"
        );
    }
}

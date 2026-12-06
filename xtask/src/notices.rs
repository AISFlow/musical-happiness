//! The notice of the Korean dictionary goes with every binary that holds it: its data
//! (mecab-ko-dic) is under the Apache License 2.0, and `NOTICE` and `about.hbs` carry
//! the notices of what the server's binary holds, which links every library of the
//! workspace that another links.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, bail};

use crate::steps;

/// What only the dictionary's notice says (`crates/analyzer/dictionary/NOTICE.txt`).
const DICTIONARY: &str = "mecab-ko-dic-2.1.1-20180720";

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

/// The check: once a package links `fvoci-analyzer` (not for its tests alone), `NOTICE`
/// and `about.hbs` carry the dictionary's notice.
///
/// # Errors
///
/// Fails if `cargo tree` fails, a file cannot be read, or one lacks the notice.
pub(crate) fn run(root: &Path, cargo: &OsStr) -> Result<()> {
    let output = Command::new(cargo)
        .args(["tree", "--workspace", "--locked", "--edges", "normal"])
        .args([
            "--invert",
            "fvoci-analyzer",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .current_dir(root)
        .output()
        .context("starting `cargo tree`")?;
    if !output.status.success() {
        bail!("`cargo tree` ended with {}", output.status);
    }
    let tree = String::from_utf8(output.stdout).context("reading `cargo tree`")?;
    let holders = holders(&tree);
    for file in ["NOTICE", "about.hbs"] {
        let text =
            std::fs::read_to_string(root.join(file)).with_context(|| format!("reading {file}"))?;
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
}

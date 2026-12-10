//! Deterministic `.xpi` packager and freshness check for `tools/zotero-plugin/`.
//!
//! Entries are sorted lexicographically by POSIX relative path, stripped of test and lint
//! files, stamped with a fixed DOS timestamp (`2020-01-01 00:00:00`) and `0o644` mode,
//! and compressed with a fixed Deflate level so every build yields identical bytes and
//! SHA-256 hash.

use std::fmt::Write as _;
use std::fs;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use sha2::{Digest as _, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::steps;

/// Source directory of the Zotero bootstrap plugin.
pub(crate) const SOURCE_DIR: &str = "tools/zotero-plugin";

/// Committed `.xpi` bundle embedded and served by `fvoci-server`.
pub(crate) const OUTPUT_XPI: &str = "crates/server/assets/zotero/fvoci.xpi";

/// Whether to verify the committed `.xpi` or rewrite it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Check,
    Write,
}

/// Runs `cargo xtask zotero-plugin [--write]`.
///
/// # Errors
///
/// Fails if reading sources, building the archive, or verifying/writing the `.xpi` fails.
pub(crate) fn run(root: &Path, mode: Mode) -> Result<()> {
    let source = root.join(SOURCE_DIR);
    let output = root.join(OUTPUT_XPI);
    let built = build_xpi(&source)?;
    let digest = hex_sha256(&built);

    match mode {
        Mode::Write => {
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            fs::write(&output, &built).with_context(|| format!("writing {}", output.display()))?;
            steps::say(&format!(
                "    wrote {OUTPUT_XPI} ({} bytes, sha256:{digest})",
                built.len()
            ));
            Ok(())
        }
        Mode::Check => {
            let committed = fs::read(&output).with_context(|| {
                format!("reading {OUTPUT_XPI}; run `cargo xtask zotero-plugin --write`")
            })?;
            if committed != built {
                bail!(
                    "{OUTPUT_XPI} is out of date with {SOURCE_DIR} (expected sha256:{digest}); \
                     run `cargo xtask zotero-plugin --write`"
                );
            }
            steps::say(&format!(
                "    {OUTPUT_XPI} matches {SOURCE_DIR} ({} bytes, sha256:{digest})",
                built.len()
            ));
            Ok(())
        }
    }
}

/// Builds the deterministic `.xpi` bytes from `source_dir`.
///
/// # Errors
///
/// Fails if `source_dir` cannot be walked, `manifest.json` is missing, or zip encoding fails.
pub(crate) fn build_xpi(source_dir: &Path) -> Result<Vec<u8>> {
    let mut entries = collect_entries(source_dir)?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    if !entries.iter().any(|(rel, _)| rel == "manifest.json") {
        bail!("{}: missing manifest.json", source_dir.display());
    }

    let fixed_time =
        DateTime::from_date_and_time(2020, 1, 1, 0, 0, 0).context("fixed DOS timestamp")?;
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(fixed_time)
        .unix_permissions(0o644);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (rel, full_path) in &entries {
            let bytes =
                fs::read(full_path).with_context(|| format!("reading {}", full_path.display()))?;
            writer
                .start_file(rel, options)
                .with_context(|| format!("starting zip entry {rel}"))?;
            writer
                .write_all(&bytes)
                .with_context(|| format!("writing zip entry {rel}"))?;
        }
        writer.finish().context("finishing zip archive")?;
    }
    Ok(cursor.into_inner())
}

fn collect_entries(source_dir: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut out = Vec::new();
    walk_dir(source_dir, source_dir, &mut out)?;
    Ok(out)
}

fn walk_dir(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let mut items: Vec<_> = fs::read_dir(dir)
        .with_context(|| format!("reading directory {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()
        .with_context(|| format!("listing directory {}", dir.display()))?;
    items.sort_by_key(fs::DirEntry::file_name);

    for entry in items {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            bail!("non-UTF-8 file name under {}", dir.display());
        };
        if should_skip(root, dir, name_str) {
            continue;
        }
        let path = entry.path();
        let file_type = entry
            .file_type()
            .with_context(|| format!("stat {}", path.display()))?;
        if file_type.is_dir() {
            walk_dir(root, &path, out)?;
        } else if file_type.is_file() {
            let rel = path
                .strip_prefix(root)
                .context("relative path under plugin root")?
                .to_str()
                .context("UTF-8 relative path")?
                .replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

fn should_skip(root: &Path, dir: &Path, name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    if dir == root && matches!(name, "tests" | "eslint.config.mjs" | "node_modules") {
        return true;
    }
    false
}

fn hex_sha256(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xpi_build_is_deterministic_sorted_and_excludes_tests() {
        let source = crate::workspace_root().join(SOURCE_DIR);
        let first = build_xpi(&source).expect("first build");
        let second = build_xpi(&source).expect("second build");
        assert_eq!(first, second, "deterministic bytes across repeated builds");

        let mut archive = zip::ZipArchive::new(Cursor::new(first)).expect("valid zip");
        let mut names = Vec::new();
        for idx in 0..archive.len() {
            let file = archive.by_index(idx).expect("zip entry");
            let name = file.name().expect("UTF-8 entry name").into_owned();
            assert!(!name.starts_with("tests/"), "tests excluded: {name}");
            assert_ne!(name, "eslint.config.mjs", "lint config excluded");
            let dt = file.last_modified().expect("fixed DOS timestamp");
            assert_eq!((dt.year(), dt.month(), dt.day()), (2020, 1, 1));
            names.push(name);
        }
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "zip entries must be sorted");
        assert!(names.contains(&"manifest.json".to_owned()));
        assert!(names.contains(&"bootstrap.js".to_owned()));
        assert!(names.contains(&"locale/ko/fvoci.ftl".to_owned()));
        assert!(names.contains(&"locale/en-US/fvoci.ftl".to_owned()));
    }
}

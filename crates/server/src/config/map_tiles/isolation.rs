//! Filesystem isolation checks for local basemap storage (`map_tiles_path`).

use std::path::{Component, Path, PathBuf};

use anyhow::{Context as _, bail};

/// Ensures `map_tiles_path` does not overlap organization `file_storage_path` or any
/// temporary cleanup directory (`tmp_dir`, `tmp_dir/uploads`, `tmp_dir/exports`), even
/// when organization files use S3.
pub(super) fn check_local_isolation(
    map_tiles_path: &Path,
    file_storage_path: &str,
    tmp_dir: &Path,
) -> anyhow::Result<()> {
    let files_trimmed = file_storage_path.trim();
    if !files_trimmed.is_empty() && paths_overlap(map_tiles_path, Path::new(files_trimmed))? {
        bail!(
            "map_tiles_path must be outside file_storage_path so basemap assets stay isolated \
             from organization file storage and garbage collection"
        );
    }
    for (label, reserved) in [
        ("tmp_path", tmp_dir.to_path_buf()),
        ("tmp_path/uploads", tmp_dir.join("uploads")),
        ("tmp_path/exports", tmp_dir.join("exports")),
    ] {
        if paths_overlap(map_tiles_path, &reserved)? {
            bail!(
                "map_tiles_path must be outside {label} so basemap assets stay isolated from \
                 temporary upload and export cleanup"
            );
        }
    }
    Ok(())
}

/// Normalizes a filesystem path lexically (resolving `.` and `..` without touching disk)
/// so overlap checks work before directories exist.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Resolves `path` to an absolute path by canonicalizing its deepest existing ancestor
/// (resolving symlinks) and lexically normalizing any remaining non-existent tail segments.
fn resolve_for_overlap(path: &Path) -> anyhow::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("resolving working directory for local basemap isolation check")?
            .join(path)
    };
    let all: Vec<Component<'_>> = absolute.components().collect();
    let mut cut = all.len();
    let mut prefix = absolute.clone();
    let mut tail: Vec<Component<'_>> = Vec::new();
    let base = loop {
        match std::fs::canonicalize(&prefix) {
            Ok(resolved) => break resolved,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                if cut <= 1 {
                    break lexical_normalize(&prefix);
                }
                cut -= 1;
                tail.push(all[cut]);
                prefix = all[..cut].iter().collect();
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!(
                        "checking symlink ancestry of {} for basemap isolation",
                        prefix.display()
                    )
                });
            }
        }
    };
    let mut combined = base;
    combined.extend(tail.into_iter().rev());
    Ok(lexical_normalize(&combined))
}

/// Whether two local directories overlap (same path or one nested inside the other) after
/// normalizing to absolute paths and resolving existing symlink ancestors.
fn paths_overlap(a: &Path, b: &Path) -> anyhow::Result<bool> {
    let a = resolve_for_overlap(a)?;
    let b = resolve_for_overlap(b)?;
    Ok(a.starts_with(&b) || b.starts_with(&a))
}

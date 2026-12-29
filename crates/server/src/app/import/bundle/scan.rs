//! Opening an archive and going through its entries, nested archives too, within the
//! budget of an import: how many, how large, and how much they unpack to.

use std::io::{self, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use super::super::archive::{
    Archive, SharedFile, check_declared_eocd_entries, count_central_headers, open_import_file,
    zip_error,
};
use super::super::bundle_path::{PathCheck, join_bundle_prefix, validate_bundle_path};
use super::super::bundle_stream::check_parse_deadline;
use super::super::summary::BundleLimits;
use super::super::zip_name::{
    EntryName, EntryPath, EntryPaths, Head, entry_name, is_apple_double_name,
};
use super::{BundleBudget, BundleEntry, OpenedArchive, SafeBundle, stream_decompress};
use crate::app::doomed::Doomed;
use crate::auth::secret::new_secret;
use crate::error::{AppError, Reason};

/// Shared mutable state threaded through recursive ZIP scanning.
struct ScanState {
    budget: BundleBudget,
    archives: Vec<OpenedArchive>,
    entries: Vec<BundleEntry>,
    paths: EntryPaths,
    skipped: Vec<String>,
    workdir: Option<Doomed>,
    deadline: Instant,
}

/// Blocking implementation of [`SafeBundle::open`].
pub(super) fn open_blocking(
    path: &Path,
    temp_root: &Path,
    limits: BundleLimits,
    deadline: Instant,
) -> Result<SafeBundle, AppError> {
    check_parse_deadline(deadline, limits.parse_timeout)?;
    let mut state = ScanState {
        budget: BundleBudget::default(),
        archives: Vec::new(),
        entries: Vec::new(),
        paths: EntryPaths::default(),
        skipped: Vec::new(),
        workdir: None,
        deadline,
    };

    let root = EntryPath::default();
    let _ = scan_zip(path, &root, 0, temp_root, &limits, &mut state)?;

    Ok(SafeBundle {
        archives: state.archives,
        entries: state.entries,
        limits,
        skipped: state.skipped,
        _workdir: state.workdir,
    })
}

/// Opens a ZIP at `path`, validates every entry against `limits` and `state.budget`, and
/// recursively scans nested `.zip` files up to `limits.max_nested_zip_depth`.
///
/// Returns whether this archive contributed at least one leaf [`BundleEntry`]; nested
/// archives that hold no leaf entries are dropped immediately to avoid holding open file
/// descriptors.
fn scan_zip(
    path: &Path,
    prefix: &EntryPath,
    depth: usize,
    temp_root: &Path,
    limits: &BundleLimits,
    state: &mut ScanState,
) -> Result<bool, AppError> {
    let remaining_entries = limits.max_entries.saturating_sub(state.budget.entries);
    let mut opened = open_zip_bounded(path, remaining_entries)?;
    if depth == 0 {
        state.budget.outer_file_len = opened.file_len;
        if opened.archive.is_empty() {
            return Err(AppError::bad_request("zip: archive has no entries"));
        }
    }
    let mut retained_index: Option<usize> = None;
    for entry_index in 0..opened.archive.len() {
        check_parse_deadline(state.deadline, limits.parse_timeout)?;
        state.budget.entries = state.budget.entries.saturating_add(1);
        if state.budget.entries > limits.max_entries {
            return Err(too_many_bundle_entries(limits.max_entries));
        }
        let name = validate_entry_metadata(&mut opened.archive, entry_index, prefix)?;
        let refused = |why| prefix.refused(&name, why);
        let normalized = match validate_bundle_path(&name.path, limits).map_err(refused)? {
            PathCheck::Directory => continue,
            PathCheck::MetadataIgnored => {
                // Still stream-check metadata entries against zip-bomb limits.
                stream_decompress(
                    &mut opened,
                    entry_index,
                    limits.max_text_entry_bytes,
                    limits,
                    Some(state.deadline),
                    &mut state.budget,
                    &mut io::sink(),
                )?;
                let skipped = prefix.join(String::new(), &name);
                state.skipped.push(skipped.written().to_owned());
                continue;
            }
            PathCheck::File(file) => {
                let joined = join_bundle_prefix(prefix.path(), &file, limits).map_err(refused)?;
                prefix.join(joined, &name)
            }
        };

        // A `._<name>` is never an archive of the bundle: it is a file, or what macOS adds
        // beside one, which its first bytes tell, read as it is measured.
        let apple_double = is_apple_double_name(normalized.path());
        if is_zip_path(normalized.path()) && !apple_double {
            scan_nested_zip(
                &mut opened,
                entry_index,
                &normalized,
                depth,
                temp_root,
                limits,
                state,
            )?;
            continue;
        }

        let entry_limit = entry_byte_limit(normalized.path(), limits);
        let mut head = Head::default();
        let unpacked_bytes = stream_decompress(
            &mut opened,
            entry_index,
            entry_limit,
            limits,
            Some(state.deadline),
            &mut state.budget,
            &mut head,
        )?;
        if apple_double && head.is_apple_double() {
            state.skipped.push(normalized.written().to_owned());
            continue;
        }
        if !state.paths.claim(&normalized)? {
            continue;
        }
        let archive_index = *retained_index.get_or_insert_with(|| {
            let idx = state.archives.len();
            state.archives.push(opened.clone());
            idx
        });
        state.entries.push(BundleEntry {
            path: normalized.path().to_owned(),
            archive_index,
            entry_index,
            unpacked_bytes,
        });
    }
    Ok(retained_index.is_some())
}

/// Unpacks a nested `.zip` entry into a generated safe filename inside `workdir` and scans it.
fn scan_nested_zip(
    opened: &mut OpenedArchive,
    entry_index: usize,
    normalized: &EntryPath,
    depth: usize,
    temp_root: &Path,
    limits: &BundleLimits,
    state: &mut ScanState,
) -> Result<(), AppError> {
    if depth >= limits.max_nested_zip_depth {
        return Err(AppError::bad_request(format_args!(
            "nested ZIP archive exceeds maximum depth of {}",
            limits.max_nested_zip_depth
        )));
    }
    if state.budget.nested_counter >= limits.max_nested_zips {
        return Err(AppError::too_large(
            format_args!(
                "archive contains more than {} nested ZIP files",
                limits.max_nested_zips
            ),
            u64::try_from(limits.max_nested_zips).unwrap_or(u64::MAX),
        )
        .with_reason(Reason::ArchiveTooLarge));
    }
    let dir = if let Some(existing) = &state.workdir {
        existing.path().to_path_buf()
    } else {
        let created = temp_root.join(format!("import-bundle-{}", new_secret()));
        std::fs::create_dir_all(&created).map_err(|error| {
            AppError::internal(format_args!("cannot create bundle work directory: {error}"))
        })?;
        state.workdir = Some(Doomed::directory(created.clone()));
        created
    };
    state.budget.nested_counter = state.budget.nested_counter.saturating_add(1);
    let safe_file = dir.join(format!("nested-{:04}.zip", state.budget.nested_counter));
    let remaining_nested_bytes = limits
        .max_total_nested_zip_bytes
        .saturating_sub(state.budget.nested_zip_bytes);
    let nested_entry_limit = limits.max_nested_zip_bytes.min(remaining_nested_bytes);
    let unpacked_zip_bytes = {
        let file = std::fs::File::create(&safe_file).map_err(|error| {
            AppError::internal(format_args!("cannot create nested ZIP temp file: {error}"))
        })?;
        let mut out = io::BufWriter::new(file);
        let written = stream_decompress(
            opened,
            entry_index,
            nested_entry_limit,
            limits,
            Some(state.deadline),
            &mut state.budget,
            &mut out,
        )?;
        out.flush().map_err(|error| {
            AppError::internal(format_args!("cannot flush nested ZIP temp file: {error}"))
        })?;
        written
    };
    state.budget.nested_zip_bytes = state
        .budget
        .nested_zip_bytes
        .saturating_add(unpacked_zip_bytes);
    let retained = scan_zip(
        &safe_file,
        &normalized.nested(state.budget.nested_counter),
        depth + 1,
        temp_root,
        limits,
        state,
    )?;
    if !retained {
        let _ = std::fs::remove_file(&safe_file);
    }
    Ok(())
}

/// Opens a ZIP archive after pre-counting central directory headers to stop entry-count bombs.
fn open_zip_bounded(path: &Path, max_entries: u64) -> Result<OpenedArchive, AppError> {
    let file = open_import_file(path, "cannot open import archive")?;
    let file_len = file
        .metadata()
        .map_err(|error| AppError::internal(format_args!("cannot read import archive: {error}")))?
        .len();
    let mut shared = SharedFile::new(Arc::new(file), file_len);
    let headers = count_central_headers(&mut shared, max_entries)
        .map_err(|error| AppError::internal(format_args!("cannot scan import archive: {error}")))?;
    if headers > max_entries {
        return Err(too_many_bundle_entries(max_entries));
    }
    check_declared_eocd_entries(&mut shared, file_len, max_entries, too_many_bundle_entries)?;
    shared.rewind_start();
    let (counted_shared, bytes_read) = shared.with_fresh_counter();
    let archive = zip::ZipArchive::new(counted_shared)
        .map(Archive::new)
        .map_err(|error| zip_error(&error))?;
    if u64::try_from(archive.len())
        .ok()
        .is_none_or(|count| count > max_entries)
    {
        return Err(too_many_bundle_entries(max_entries));
    }
    Ok(OpenedArchive {
        archive,
        file_len,
        bytes_read,
    })
}

/// Reads the name of the entry `index` in the folder at `prefix`, as [`entry_name`] reads
/// the archive's, and checks its header metadata (encryption, symlinks, special Unix file
/// modes), refusing the entry by that name.
fn validate_entry_metadata(
    archive: &mut Archive,
    index: usize,
    prefix: &EntryPath,
) -> Result<EntryName, AppError> {
    let unmarked = archive.unmarked();
    let entry = archive
        .by_index_raw(index)
        .map_err(|error| zip_error(&error))?;
    let name =
        entry_name(entry.name_raw(), entry.flags().as_u16(), unmarked).map_err(|unreadable| {
            AppError::bad_request(format_args!("the name of an archive entry {unreadable}"))
        })?;
    // 0 = unspecified (DOS/Windows); 0o100_000 = regular file; 0o040_000 = directory.
    // Reject symlinks (0o120_000), FIFOs (0o010_000), devices (0o020_000 / 0o060_000),
    // and sockets (0o140_000).
    let special = entry
        .unix_mode()
        .is_some_and(|mode| !matches!(mode & 0o170_000, 0 | 0o100_000 | 0o040_000));
    let refused = if entry.encrypted() {
        "is encrypted, which an import does not read"
    } else if entry.is_symlink() {
        "is a symbolic link, which an import does not follow"
    } else if special {
        "is a special file (a device, a FIFO or a socket)"
    } else {
        return Ok(name);
    };
    Err(prefix.refused(&name, refused))
}

/// Checks both per-entry ratio (against the minimum of header and actual raw bytes read)
/// and overall archive ratio (against `budget.outer_file_len`, defeating overlapping and
/// multi-layer nested ZIP bombs).
pub(super) fn check_compression_ratios(
    entry_read: u64,
    header_compressed: u64,
    raw_read: u64,
    budget: &BundleBudget,
    limits: &BundleLimits,
) -> Result<(), AppError> {
    if entry_read > limits.min_ratio_check_bytes {
        let effective_compressed = if raw_read > 0 {
            header_compressed.min(raw_read)
        } else {
            header_compressed
        };
        let max_by_ratio = effective_compressed
            .max(1)
            .saturating_mul(limits.max_compression_ratio);
        if entry_read > max_by_ratio {
            return Err(AppError::too_large(
                format_args!(
                    "archive entry exceeds maximum compression ratio ({}:1)",
                    limits.max_compression_ratio
                ),
                limits.max_compression_ratio,
            )
            .with_reason(Reason::ArchiveEntryTooLarge));
        }
    }
    if budget.outer_file_len > 0 && budget.total_unpacked > limits.min_ratio_check_bytes {
        let max_global = budget
            .outer_file_len
            .max(1)
            .saturating_mul(limits.max_compression_ratio);
        if budget.total_unpacked > max_global {
            return Err(AppError::too_large(
                format_args!(
                    "archive exceeds maximum overall compression ratio ({}:1)",
                    limits.max_compression_ratio
                ),
                limits.max_compression_ratio,
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
    }
    Ok(())
}

fn is_zip_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

fn entry_byte_limit(path: &str, limits: &BundleLimits) -> u64 {
    let is_text = Path::new(path).extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("md")
            || ext.eq_ignore_ascii_case("markdown")
            || ext.eq_ignore_ascii_case("csv")
            || ext.eq_ignore_ascii_case("json")
    });
    if is_text {
        limits.max_text_entry_bytes
    } else {
        limits.max_file_bytes
    }
}

fn too_many_bundle_entries(limit: u64) -> AppError {
    AppError::too_large(
        format_args!("import archive has more than {limit} entries"),
        limit,
    )
    .with_reason(Reason::ArchiveTooLarge)
}

//! What a file sent to the hub is, told the same way by its dry run and its commit: by
//! its name, its first bytes and, for a ZIP, the names of its entries.
//!
//! Another app's export is told only where nothing else the hub takes looks the same:
//! an `.ics` file or one that begins `BEGIN:VCALENDAR`, an Evernote `.enex`, a Bear
//! `.bear2bk`, `.textpack` or `.textbundle`, and in a ZIP Confluence's `entities.xml` at its root, a
//! Takeout's `Takeout/Keep/` or a Logseq graph's `logseq/config.edn`. A task manager's or
//! a tracker's CSV or JSON, Apple Notes and Roam look like a spreadsheet, a Trello board
//! or a vault: the member names their format ([`super::exports`]).

use std::io::Read as _;
use std::path::Path;

use super::registry::MigrationFormat;
use crate::app::import::MAX_ENTRIES;
use crate::app::import::archive::{Archive, entry_name, open_import_file, too_many_entries};
use crate::app::import::bundle::read_bounded_file;
use crate::error::{AppError, Reason};

/// The UTF-8 byte order mark an export may begin with.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// The export a file is that its name or its first bytes tell apart (none is a ZIP the
/// hub reads otherwise: a Bear backup is one by its name alone).
pub(super) fn export_of_file(ext: Option<&str>, magic: &[u8]) -> Option<MigrationFormat> {
    let text = magic.strip_prefix(BOM).unwrap_or(magic);
    match ext {
        Some("ics" | "ical") => Some(MigrationFormat::Ics),
        Some("enex") => Some(MigrationFormat::Evernote),
        Some("bear2bk" | "textpack" | "textbundle") => Some(MigrationFormat::Bear),
        _ => text
            .starts_with(b"BEGIN:VCALENDAR")
            .then_some(MigrationFormat::Ics),
    }
}

/// The export an entry of a ZIP (its directory, `.` at the root, and its name) tells.
fn export_of_entry(dir: &str, filename: &str) -> Option<MigrationFormat> {
    if dir == "." && filename == "entities.xml" {
        return Some(MigrationFormat::Confluence);
    }
    if dir == "Takeout/Keep" || dir.starts_with("Takeout/Keep/") {
        return Some(MigrationFormat::Keep);
    }
    let graph = dir == "logseq" || dir.ends_with("/logseq");
    (graph && filename == "config.edn").then_some(MigrationFormat::Logseq)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BundleNesting {
    Flat,
    HasNestedZip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ZipKind {
    OfficeDocument,
    Xlsx,
    NativeFvoci,
    /// An Anki deck package: `collection.anki2`, `.anki21` or `.anki21b` at the root.
    Anki,
    /// An IMS Common Cartridge: `imsmanifest.xml` at the root.
    CommonCartridge,
    /// Another app's export that its entries tell apart: Confluence's `entities.xml` at
    /// the root, a Takeout's `Takeout/Keep/`, a Logseq graph's `logseq/config.edn`.
    Export(MigrationFormat),
    ExternalBundle(BundleNesting),
}

/// What a ZIP is, by the names of its entries, every entry looked at first: a native
/// archive, then an Anki deck, a Common Cartridge, an office document, a workbook,
/// another app's export its entries tell apart, and otherwise a bundle of Markdown,
/// whatever order the entries come in.
pub(super) fn classify_zip(zip: &Archive) -> Result<ZipKind, AppError> {
    if zip.is_empty() {
        return Err(AppError::bad_request("zip: archive has no entries"));
    }
    if u64::try_from(zip.len()).map_or(true, |entries| entries > MAX_ENTRIES) {
        return Err(too_many_entries());
    }
    let mut seen = [false; 5];
    let mut nesting = BundleNesting::Flat;
    let mut export = None;
    for index in 0..zip.len() {
        let (dir, filename) = entry_name(zip, index)?;
        let root = dir == ".";
        seen[0] |= root && filename == "version.json";
        seen[1] |= root
            && matches!(
                filename.as_str(),
                "collection.anki2" | "collection.anki21" | "collection.anki21b"
            );
        seen[2] |= root && filename == "imsmanifest.xml";
        seen[3] |= (dir == "word" && filename == "document.xml")
            || (dir == "Contents" && (filename == "section0.xml" || filename == "header.xml"));
        seen[4] |= dir == "xl" && filename == "workbook.xml";
        if lowercase_extension(&filename).as_deref() == Some("zip") {
            nesting = BundleNesting::HasNestedZip;
        }
        export = export.or_else(|| export_of_entry(&dir, &filename));
    }
    let kinds = [
        ZipKind::NativeFvoci,
        ZipKind::Anki,
        ZipKind::CommonCartridge,
        ZipKind::OfficeDocument,
        ZipKind::Xlsx,
    ];
    let bundle = export.map_or(ZipKind::ExternalBundle(nesting), ZipKind::Export);
    Ok(seen
        .iter()
        .zip(kinds)
        .find_map(|(&seen, kind)| seen.then_some(kind))
        .unwrap_or(bundle))
}

pub(super) async fn read_file_header(path: &Path) -> Result<(u64, [u8; 16]), AppError> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = open_import_file(&path, "cannot open migration file")?;
        let len = file
            .metadata()
            .map_err(|e| AppError::internal(format_args!("cannot stat migration file: {e}")))?
            .len();
        let mut magic = [0_u8; 16];
        let _ =
            file.by_ref().take(16).read(&mut magic).map_err(|e| {
                AppError::internal(format_args!("cannot read migration header: {e}"))
            })?;
        Ok((len, magic))
    })
    .await
    .map_err(|e| AppError::internal(format_args!("header read worker failed: {e}")))?
}

pub(super) async fn read_bounded_file_with_413(
    path: &Path,
    max_bytes: u64,
) -> Result<Vec<u8>, AppError> {
    read_bounded_file(path, max_bytes).await.map_err(|error| {
        if error.status() == 413 {
            AppError::payload_too_large(max_bytes).with_reason(Reason::FileTooLarge)
        } else {
            error
        }
    })
}

pub(super) fn lowercase_extension(file_name: &str) -> Option<String> {
    Path::new(file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
}

pub(super) fn starts_with_json_object(magic: &[u8]) -> bool {
    let stripped = magic.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(magic);
    stripped
        .iter()
        .copied()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| b == b'{')
}

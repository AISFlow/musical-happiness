//! The entries of a container's files in a native archive: each file the blocks show,
//! once, under a name of its own in the container's folder that every system takes.
//!
//! A stored name fvoci makes now is such a name already (`FilePlace::at`), and is its
//! entry as it is. One a database kept from before (`report.`, `notes `, `NUL.pdf`, `a:b`)
//! is written under its projection ([`CleanFilename::windows_safe`]), so that no name
//! sinks the export; where two files, or a file and `container.jsonl`, would have one
//! entry, whatever the case of its letters, the later is numbered `-2` before its
//! extension, which keeps a name a body may show one ([`fvoci_model::is_file_id`]). The
//! blocks, `fileNames` and `missingFiles` name the entries, which an import reads as the
//! stored names of the archive.

use std::collections::{BTreeMap, HashSet};

use fvoci_model::{
    ATTACHMENT_FILE_FIELD, Block, BlockType, CleanFilename, MAX_FILENAME_BYTES,
    OLD_ATTACHMENT_FILE_FIELD, is_portable_path,
};

/// The name of a container's own entry, which no file's may be.
const CONTAINER_LINES: &str = "container.jsonl";

/// The files a container's blocks show, in the order they show them, and the entry of
/// each.
#[derive(Debug, Default)]
pub(super) struct Entries {
    /// The stored names, each once, in the order the blocks show them.
    files: Vec<String>,
    /// The entry of each stored name.
    entry_of: BTreeMap<String, String>,
}

impl Entries {
    /// The files `blocks` show that may be entries (`is_stored_name`), and their entries.
    pub(super) fn of(blocks: &[Block]) -> Self {
        let mut files = Vec::new();
        let mut seen = HashSet::new();
        for block in blocks {
            for filename in block.shown_files() {
                // An attachment block names its file as a client wrote it. A name that
                // cannot be a stored name would be read back as another entry of the
                // archive, or clash with one.
                if is_stored_name(&filename) && seen.insert(filename.clone()) {
                    files.push(filename);
                }
            }
        }
        let entry_of = entries_of(&files);
        Self { files, entry_of }
    }

    /// Each stored name and its entry, in the order the blocks show them.
    pub(super) fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.files
            .iter()
            .map(|stored| (stored.as_str(), self.entry(stored)))
    }

    /// The entry of `stored`, one of [`Entries::iter`]'s; `stored` itself otherwise.
    pub(super) fn entry<'a>(&'a self, stored: &'a str) -> &'a str {
        self.entry_of.get(stored).map_or(stored, String::as_str)
    }

    /// `names`, by stored name, by entry.
    pub(super) fn keyed(&self, names: BTreeMap<String, String>) -> BTreeMap<String, String> {
        names
            .into_iter()
            .map(|(stored, name)| (self.entry(&stored).to_owned(), name))
            .collect()
    }

    /// Points `blocks` at the entries: their bodies' images and file blocks, and the file
    /// of an attachment. A block whose files are their entries is left as it is.
    pub(super) fn point(&self, blocks: &mut [Block]) {
        let renamed = |stored: &str| {
            let entry = self.entry(stored);
            (entry != stored).then(|| entry.to_owned())
        };
        for block in blocks {
            if !block
                .shown_files()
                .iter()
                .any(|stored| renamed(stored).is_some())
            {
                continue;
            }
            if block.block_type == BlockType::Attachment {
                for key in [ATTACHMENT_FILE_FIELD, OLD_ATTACHMENT_FILE_FIELD] {
                    let entry = block
                        .fields
                        .get(key)
                        .and_then(|value| renamed(value.as_str()?));
                    if let Some(entry) = entry {
                        block.fields.insert(key.to_owned(), entry.into());
                    }
                }
            }
            // Every file has an entry, so nothing of the body goes.
            block.body = block.body.take().and_then(|body| {
                body.with_files_renamed(|stored| {
                    Some(renamed(stored).unwrap_or_else(|| stored.to_owned()))
                })
            });
        }
    }
}

/// Whether `name`, which a block shows, can be the name of an entry of the archive's
/// container folder: not empty, without a separator, and none of the archive's own.
pub(in crate::app) fn is_stored_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && !matches!(name, "." | ".." | "container.jsonl" | "version.json")
}

/// The entry of each of `files`: a name every system takes as it is first, in the order of
/// the names, then the projection of each other one, numbered where it is taken.
fn entries_of(files: &[String]) -> BTreeMap<String, String> {
    let mut sorted: Vec<&String> = files.iter().collect();
    sorted.sort_unstable();
    let (portable, projected): (Vec<&String>, Vec<&String>) = sorted
        .into_iter()
        .partition(|stored| is_portable_path(stored));
    let mut taken = HashSet::from([CONTAINER_LINES.to_owned()]);
    let mut entries = BTreeMap::new();
    for stored in portable {
        entries.insert(stored.clone(), own(stored, &mut taken));
    }
    if !projected.is_empty() {
        // The stored names stay out of the log: they are what the files are asked for by.
        tracing::debug!(
            files = projected.len(),
            "stored names not every system takes are written under their projections"
        );
    }
    for stored in projected {
        entries.insert(stored.clone(), own(&projection(stored), &mut taken));
    }
    entries
}

/// `stored` as every system takes it: the projection of the name it is, or of what is
/// left of it where it is none (a control character in it), `file` where nothing is.
fn projection(stored: &str) -> String {
    CleanFilename::parse(stored)
        .ok()
        .or_else(|| CleanFilename::from_title(stored))
        .map_or_else(
            || "file".to_owned(),
            |name| name.windows_safe().into_string(),
        )
}

/// `name`, or the first of `name-2`, `name-3`, … with the number before its extension,
/// that is not `taken` whatever the case of its letters; taken from then on.
fn own(name: &str, taken: &mut HashSet<String>) -> String {
    let (stem, extension) = split_extension(name);
    let mut count = 1_u32;
    loop {
        let candidate = if count == 1 {
            name.to_owned()
        } else {
            numbered(stem, count, extension)
        };
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        count += 1;
    }
}

/// `stem-countextension`, the stem cut between its characters so that the name keeps to
/// [`MAX_FILENAME_BYTES`].
fn numbered(stem: &str, count: u32, extension: &str) -> String {
    let suffix = format!("-{count}{extension}");
    let room = MAX_FILENAME_BYTES.saturating_sub(suffix.len());
    let mut end = stem.len().min(room);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &stem[..end])
}

/// The stem and the extension of `name`: its last `.` and the ASCII letters or digits
/// after it, where there are some and something before it; else no extension.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot)
            if dot > 0
                && dot + 1 < name.len()
                && name[dot + 1..]
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric()) =>
        {
            name.split_at(dot)
        }
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests;

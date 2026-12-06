//! The entries of a container's files in a native archive: each file the blocks show,
//! once, under a name of its own in the container's folder that every system takes.
//!
//! A stored name fvoci makes now is such a name already (`FilePlace::at`), and is its
//! entry as it is. One a database kept from before (`report.`, `notes `, `NUL.pdf`, `a:b`)
//! is written under its projection ([`CleanFilename::windows_safe`]), so that no name
//! sinks the export; where two files, or a file and `container.jsonl`, would have one
//! entry, whatever the case of its letters, the later is numbered `-2` before its
//! extension. Each is cut to the longest a name may be, and the entry of a name a body may
//! show ([`fvoci_model::is_file_id`]) to the longest such a name may be, as an import reads
//! the body again. The blocks, `fileNames` and `missingFiles` name the entries, which an
//! import reads as the stored names of the archive.

use std::collections::{BTreeMap, HashSet};

use fvoci_model::{
    ATTACHMENT_FILE_FIELD, Block, BlockType, CleanFilename, MAX_FILENAME_BYTES,
    OLD_ATTACHMENT_FILE_FIELD, is_file_id, is_portable_path, split_extension,
};

/// The name of a container's own entry, which no file's may be.
const CONTAINER_LINES: &str = "container.jsonl";

/// The most bytes of a name a body may show a file by ([`is_file_id`]).
const FILE_ID_BYTES: usize = 100;

/// What the entry of a stored name keeps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    /// That of a name a body may show ([`is_file_id`]): [`FILE_ID_BYTES`], and numbered
    /// before its last dot, as such a name stays one only so.
    FileId,
    /// That of any other: [`MAX_FILENAME_BYTES`].
    Name,
}

impl Room {
    /// What the entry of `stored` keeps to.
    fn of(stored: &str) -> Self {
        if is_file_id(stored) {
            Self::FileId
        } else {
            Self::Name
        }
    }

    /// The most bytes of the entry.
    const fn bytes(self) -> usize {
        match self {
            Self::FileId => FILE_ID_BYTES,
            Self::Name => MAX_FILENAME_BYTES,
        }
    }
}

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
        entries.insert(stored.clone(), own(stored, Room::of(stored), &mut taken));
    }
    if !projected.is_empty() {
        // The stored names stay out of the log: they are what the files are asked for by.
        tracing::debug!(
            files = projected.len(),
            "stored names not every system takes are written under their projections"
        );
    }
    for stored in projected {
        let entry = own(&projection(stored), Room::of(stored), &mut taken);
        entries.insert(stored.clone(), entry);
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

/// `name`, or the first of `name-2`, `name-3`, … that is not `taken` whatever the case of
/// its letters, each kept to `room`; taken from then on.
fn own(name: &str, room: Room, taken: &mut HashSet<String>) -> String {
    let mut count = 1_u32;
    loop {
        let candidate = numbered(name, count, room);
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        count += 1;
    }
}

/// `name` numbered `count` (as it is, the first) and cut to the bytes of `room`. The number
/// goes before the extension a cut keeps ([`split_extension`]), and in a name a body may
/// show ([`Room::FileId`]) before its last dot whatever follows it. The stem is cut, without
/// the dots and spaces a cut leaves at its end, which would end a name or make an empty part
/// of one; past an extension a cut keeps, what follows the dot is cut at its end.
fn numbered(name: &str, count: u32, room: Room) -> String {
    let number = if count == 1 {
        String::new()
    } else {
        format!("-{count}")
    };
    let (stem, extension) = split_extension(name);
    if let (Room::FileId, "", Some(dot)) = (room, extension, name.rfind('.')) {
        let (stem, last) = name.split_at(dot);
        let left = room.bytes().saturating_sub(stem.len() + number.len());
        return format!("{stem}{number}{}", cut(last, left));
    }
    let room = room.bytes().saturating_sub(number.len() + extension.len());
    let stem = if stem.len() <= room {
        stem
    } else {
        cut(stem, room).trim_end_matches(['.', ' '])
    };
    format!("{stem}{number}{extension}")
}

/// `text` cut between its characters to at most `room` bytes.
fn cut(text: &str, room: usize) -> &str {
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests;

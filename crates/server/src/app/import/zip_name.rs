//! The one reading of the name of an entry of a ZIP archive that another program made: an
//! export of Notion now, a library of Zotero to come.
//!
//! APPNOTE 4.4.4 marks a name of UTF-8 with bit 11 of an entry's flags; without it a name
//! is IBM437 by the letter, and in practice whatever the system that zipped it used.
//! macOS's Archive Utility and most tools write UTF-8 without the bit; Windows Explorer
//! writes the names of a Korean Windows in CP949 and sets no bit. So a name is UTF-8 where
//! the bit says so; the others are CP949 where one of the archive's names is not UTF-8,
//! as one tool wrote them all, and UTF-8 otherwise ([`Unmarked`]); and then composed (NFC):
//! what macOS writes decomposed (NFD) reads as what Windows and the web send. Two entries whose
//! paths are one once composed, the folders of archives nested in another's included,
//! refuse the archive ([`EntryPaths`]): the import would keep one of them.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use encoding_rs::EUC_KR;
use unicode_normalization::UnicodeNormalization as _;

use crate::error::{AppError, Reason};

/// The bit of an entry's general purpose flags that says its name is UTF-8.
pub(crate) const UTF8_NAME: u16 = 1 << 11;

/// Why the name of an entry cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum UnreadableName {
    /// Bit 11 says it is UTF-8, and it is not.
    #[error("is marked UTF-8 and is not")]
    MarkedUtf8,
    /// It is neither UTF-8 nor CP949.
    #[error("is neither UTF-8 nor CP949")]
    Unknown,
}

/// The name of an entry: the path the import knows it by, and the name it was written with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EntryName {
    /// The name composed (NFC).
    pub(crate) path: String,
    /// The name as the archive has it, read but not composed: what a refusal names it by.
    pub(crate) written: String,
}

/// How the names of an archive that bit 11 does not mark are read: by one tool that wrote
/// them all, so as one. Some CP949 names are valid UTF-8 too (`짜.zip` is the bytes of
/// `¥.zip`), and only the others of the archive tell them apart; an archive of such names
/// alone reads as UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unmarked {
    /// Every name of the archive is UTF-8.
    Utf8,
    /// A name of the archive is not UTF-8: each not marked is CP949.
    Cp949,
}

impl Unmarked {
    /// How the unmarked names of the archive whose names are `names` are read. A name that
    /// bit 11 marks and that is not UTF-8 refuses the archive where it is read, so it may
    /// be among them.
    pub(crate) fn of<'a>(mut names: impl Iterator<Item = &'a [u8]>) -> Self {
        if names.any(|raw| std::str::from_utf8(raw).is_err()) {
            Self::Cp949
        } else {
            Self::Utf8
        }
    }
}

/// The name of an entry, from its bytes as the archive holds them (`raw`) and its general
/// purpose flags: UTF-8 if bit 11 is set; else as the archive's names are read
/// (`unmarked`): CP949 (WHATWG's `EUC-KR`, which is Windows' code page 949) or UTF-8, and
/// CP949 if it is not UTF-8. Its path is composed (NFC).
///
/// # Errors
///
/// Returns why the bytes are no name: marked UTF-8 and not, or neither of the two. No
/// byte is ever read as U+FFFD.
pub(crate) fn entry_name(
    raw: &[u8],
    flags: u16,
    unmarked: Unmarked,
) -> Result<EntryName, UnreadableName> {
    let cp949 = || {
        EUC_KR
            .decode_without_bom_handling_and_without_replacement(raw)
            .ok_or(UnreadableName::Unknown)
    };
    let text = match std::str::from_utf8(raw) {
        Ok(text) if flags & UTF8_NAME != 0 || unmarked == Unmarked::Utf8 => Cow::Borrowed(text),
        Err(_) if flags & UTF8_NAME != 0 => return Err(UnreadableName::MarkedUtf8),
        _ => cp949()?,
    };
    Ok(EntryName {
        path: text.nfc().collect(),
        written: text.into_owned(),
    })
}

/// The path of an entry within an archive and the archives nested in it: as the import
/// knows it, composed (NFC), and as the archives wrote it, each name read but not composed;
/// and the archive it is in, the outer one 0. Only [`EntryPath::join`] makes one, from a
/// name as read, so that two paths written apart are told apart however deep they are
/// nested ([`EntryPaths::claim`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EntryPath {
    path: String,
    written: String,
    archive: usize,
}

impl EntryPath {
    /// The entry of `name` in the folder at `self` (the outer archive's root where it is
    /// the default), known by `path`: what the caller made of `name`'s path under `self`'s.
    pub(crate) fn join(&self, path: String, name: &EntryName) -> Self {
        let written = if self.written.is_empty() {
            name.written.clone()
        } else {
            format!("{}/{}", self.written, name.written)
        };
        Self {
            path,
            written,
            archive: self.archive,
        }
    }

    /// The root of the archive `archive` that the entry at `self` is: the folder it is in,
    /// as known and as written.
    pub(crate) fn nested(&self, archive: usize) -> Self {
        let up = |text: &str| text.rsplit_once('/').map_or("", |(up, _)| up).to_owned();
        Self {
            path: up(&self.path),
            written: up(&self.written),
            archive,
        }
    }

    /// The path as the import knows it.
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// The path as the archives wrote it.
    pub(crate) fn written(&self) -> &str {
        &self.written
    }

    /// The refusal of the entry `name` in the folder at `self`, for `why`: a bad request
    /// that names it as it was written ([`spelled`]).
    pub(crate) fn refused(&self, name: &EntryName, why: impl std::fmt::Display) -> AppError {
        let entry = self.join(String::new(), name);
        AppError::bad_request(format_args!(
            "the archive entry \"{}\" {why}",
            spelled(&entry.written)
        ))
    }
}

/// The paths the entries of an archive are known by, each with the entry that claimed it.
#[derive(Debug, Default)]
pub(crate) struct EntryPaths(HashMap<String, Claimed>);

/// The entry that claimed a path first, and the archives that hold it.
#[derive(Debug)]
struct Claimed {
    first: EntryPath,
    archives: HashSet<usize>,
}

impl EntryPaths {
    /// Claims the path of `entry`, and returns whether it is new: an entry written as one of
    /// another archive was before is that entry again, which the parts of an export split in
    /// several may each hold, and is read once.
    ///
    /// # Errors
    ///
    /// Returns a bad request with the reason `archive_entries_collide` where another entry
    /// has its path: `café.md` written composed and decomposed, side by side as an archive
    /// made on Linux holds them or in two folders of such names, or one name in CP949 and in
    /// UTF-8 in one archive. It names both, each character outside ASCII as its code point,
    /// as the two read alike otherwise.
    pub(crate) fn claim(&mut self, entry: &EntryPath) -> Result<bool, AppError> {
        let claimed = match self.0.entry(entry.path.clone()) {
            Entry::Vacant(vacant) => {
                vacant.insert(Claimed {
                    first: entry.clone(),
                    archives: HashSet::from([entry.archive]),
                });
                return Ok(true);
            }
            Entry::Occupied(claimed) => claimed.into_mut(),
        };
        // Another part holds it once, as the first: an archive holds it once.
        if claimed.first.written == entry.written && claimed.archives.insert(entry.archive) {
            return Ok(false);
        }
        Err(AppError::bad_request(format_args!(
            "the entries \"{}\" and \"{}\" of the archive are one path, \"{}\", once their \
             names are read and composed (NFC)",
            spelled(&claimed.first.written),
            spelled(&entry.written),
            spelled(&entry.path),
        ))
        .with_reason(Reason::ArchiveEntriesCollide))
    }
}

/// The most characters of a name [`spelled`] writes, before `…`: a path may be as long as
/// an archive allows, and is told from the others by much less.
const SPELLED_CHARS: usize = 300;

/// `name` with each character outside ASCII, or a control one, as its code point
/// (`cafe\u{301}.md`): what a refusal names an entry by, as some read alike otherwise.
/// Past [`SPELLED_CHARS`] characters, `…`.
pub(crate) fn spelled(name: &str) -> String {
    let mut characters = name.chars();
    let mut spelled: String = characters
        .by_ref()
        .take(SPELLED_CHARS)
        .map(|character| {
            if character.is_ascii_graphic() || character == ' ' {
                character.to_string()
            } else {
                character.escape_unicode().to_string()
            }
        })
        .collect();
    if characters.next().is_some() {
        spelled.push('…');
    }
    spelled
}

/// Whether the segments of an entry's path are what macOS's Archive Utility and Finder add
/// beside the files by its path alone: the `__MACOSX/` tree of resource forks, and
/// `.DS_Store`. An `AppleDouble` `._<name>` beside a file is told by its bytes
/// ([`Head::is_apple_double`]).
pub(crate) fn is_macos_metadata(parts: &[&str]) -> bool {
    parts.first().is_some_and(|&first| first == "__MACOSX")
        || parts.last().is_some_and(|&last| last == ".DS_Store")
}

/// Whether the last segment of `path` is named as an `AppleDouble` file is (`._<name>`).
pub(crate) fn is_apple_double_name(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|last| last.starts_with("._"))
}

/// The magic number an `AppleDouble` file begins with (RFC 1740).
const APPLE_DOUBLE_MAGIC: [u8; 4] = [0x00, 0x05, 0x16, 0x07];

/// The first bytes written to it, the rest let go: what an entry begins with, read as the
/// entry is unpacked to be measured.
#[derive(Debug, Default)]
pub(crate) struct Head {
    bytes: Vec<u8>,
}

impl Head {
    /// Whether the bytes begin as an `AppleDouble` file's do.
    pub(crate) fn is_apple_double(&self) -> bool {
        self.bytes == APPLE_DOUBLE_MAGIC
    }
}

impl std::io::Write for Head {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let room = APPLE_DOUBLE_MAGIC.len().saturating_sub(self.bytes.len());
        self.bytes.extend(bytes.iter().take(room));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

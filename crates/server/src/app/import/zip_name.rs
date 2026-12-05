//! The one reading of the name of an entry of a ZIP archive that another program made: an
//! export of Notion now, a library of Zotero to come.
//!
//! APPNOTE 4.4.4 marks a name of UTF-8 with bit 11 of an entry's flags; without it a name
//! is IBM437 by the letter, and in practice whatever the system that zipped it used.
//! macOS's Archive Utility and most tools write UTF-8 without the bit; Windows Explorer
//! writes the names of a Korean Windows in CP949 and sets no bit. So a name is UTF-8 where
//! the bit says so, else UTF-8 where it is that, else CP949, and then composed (NFC): what
//! macOS writes decomposed (NFD) reads as what Windows and the web send.

use std::borrow::Cow;

use encoding_rs::EUC_KR;
use unicode_normalization::UnicodeNormalization as _;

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

/// The name of an entry, from its bytes as the archive holds them (`raw`) and its general
/// purpose flags: UTF-8 if bit 11 is set; else UTF-8 if it is valid UTF-8; else CP949
/// (WHATWG's `EUC-KR`, which is Windows' code page 949). Composed (NFC).
///
/// # Errors
///
/// Returns why the bytes are no name: marked UTF-8 and not, or neither of the two. No
/// byte is ever read as U+FFFD.
pub(crate) fn entry_name(raw: &[u8], flags: u16) -> Result<String, UnreadableName> {
    let text = match std::str::from_utf8(raw) {
        Ok(text) => Cow::Borrowed(text),
        Err(_) if flags & UTF8_NAME != 0 => return Err(UnreadableName::MarkedUtf8),
        Err(_) => EUC_KR
            .decode_without_bom_handling_and_without_replacement(raw)
            .ok_or(UnreadableName::Unknown)?,
    };
    Ok(text.nfc().collect())
}

/// Whether the segments of an entry's path are what macOS's Archive Utility and Finder add
/// beside the files: the `__MACOSX/` tree of resource forks, the `AppleDouble` `._<name>`
/// beside a file, and `.DS_Store`.
pub(crate) fn is_macos_metadata(parts: &[&str]) -> bool {
    parts.first().is_some_and(|&first| first == "__MACOSX")
        || parts
            .last()
            .is_some_and(|&last| last == ".DS_Store" || last.starts_with("._"))
}

#[cfg(test)]
mod tests;

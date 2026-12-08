//! The name of a file as fvoci keeps it, whichever system sent it ([`CleanFilename`]),
//! and the name every system takes for it ([`CleanFilename::windows_safe`]).
//!
//! One rule for every name of a file that comes in (a multipart `filename`, the `name` of
//! an upload in parts, an archive's entry) and every name fvoci gives a
//! file it writes (an export's entries, a download's `Content-Disposition`): storage keeps
//! the NFC name, and a file system or a header gets its Windows projection.

use std::fmt;
use std::str::FromStr;

use unicode_normalization::UnicodeNormalization as _;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::hidden::is_invisible_or_control;
use crate::refusal::RefusalReason;

/// The most bytes of UTF-8 a name has: what every common file system takes. ext4 and APFS
/// count 255 bytes, NTFS 255 UTF-16 code units, which 255 bytes of UTF-8 never pass.
pub const MAX_FILENAME_BYTES: usize = 255;

/// The most bytes of a name as it is sent that [`CleanFilename::parse`] reads: longer than
/// any path a system takes (`PATH_MAX`), so the name of no file.
pub const MAX_SENT_FILENAME_BYTES: usize = 4096;

/// The longest extension, its dot included, that a cut keeps whole: as long as one a stored
/// name takes over from its upload.
const MAX_KEPT_EXTENSION_BYTES: usize = 17;

/// What Windows takes in no name beside the control characters, which a clean name has
/// none of: each is `_` in [`CleanFilename::windows_safe`].
const NOT_ON_WINDOWS: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// What Windows drops from the end of a name.
const WINDOWS_DROPS_AT_END: [char; 2] = [' ', '.'];

/// The names Windows keeps for its devices, whatever follows the first dot (`NUL.pdf` and
/// `CON.notes.md` are one) and whatever the case of their letters: those Microsoft's
/// "Naming Files, Paths, and Namespaces" lists, the ports of `0` and of superscript digits
/// among them.
const DEVICES: [&str; 30] = [
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// The name of a file: what follows the last `/` or `\` of the name sent, in NFC, without
/// control characters and without characters that show nothing or turn the text around
/// ([`is_invisible_or_control`]), neither blank nor `.` or `..`, and at most
/// [`MAX_FILENAME_BYTES`] bytes, cut between graphemes before its extension.
///
/// Storage keeps it as it is; what a file system or a header is given is
/// [`CleanFilename::windows_safe`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct CleanFilename(String);

/// Why a name sent is not the name of a file. It reads as what follows "the name" in a
/// sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnfitFilename {
    /// It is longer than [`MAX_SENT_FILENAME_BYTES`] bytes.
    #[error("is longer than {MAX_SENT_FILENAME_BYTES} bytes")]
    TooLong,
    /// It has a control character in it: U+0000 to U+001F, U+007F, U+0080 to U+009F.
    #[error("has a control character in it")]
    Control,
    /// It has a character in it that shows nothing or turns the text around: a
    /// bidirectional override or isolate, a zero-width mark, a soft hyphen, a tag.
    #[error("has a character in it that shows nothing or turns the text around")]
    Hidden,
    /// Nothing but blanks follows its last `/` or `\`: it names a directory, or nothing.
    #[error(r"is blank after its last `/` or `\`")]
    Blank,
    /// What follows its last `/` or `\` is `.` or `..`: a directory.
    #[error(r"is `.` or `..` after its last `/` or `\`")]
    Dots,
}

impl UnfitFilename {
    /// The reason a refusal of the name gives.
    #[must_use]
    pub fn reason(self) -> RefusalReason {
        match self {
            Self::TooLong => RefusalReason::TooLong,
            Self::Control | Self::Hidden => RefusalReason::InvalidCharacters,
            Self::Blank => RefusalReason::Required,
            Self::Dots => RefusalReason::InvalidFormat,
        }
    }
}

impl CleanFilename {
    /// Reads the name a client sent for a file: its last segment, whichever way its
    /// directories are parted (`C:\fakepath\a.pdf` is `a.pdf`), in NFC, cut to
    /// [`MAX_FILENAME_BYTES`] bytes. A clean name reads back as itself.
    ///
    /// # Errors
    ///
    /// Returns the first of the causes, in the order of [`UnfitFilename`], that the name
    /// has; a control or hidden character refuses it wherever it is, in a directory too.
    pub fn parse(sent: &str) -> Result<Self, UnfitFilename> {
        if sent.len() > MAX_SENT_FILENAME_BYTES {
            return Err(UnfitFilename::TooLong);
        }
        if sent.chars().any(char::is_control) {
            return Err(UnfitFilename::Control);
        }
        if sent.chars().any(is_invisible_or_control) {
            return Err(UnfitFilename::Hidden);
        }
        let last = sent.rsplit(['/', '\\']).next().unwrap_or(sent);
        Self::fitted(&last.nfc().collect::<String>())
    }

    /// Reads one path segment in NFC without stripping `/` or `\` and without silently
    /// truncating past [`MAX_FILENAME_BYTES`] bytes (used by WebDAV path handling).
    ///
    /// # Errors
    ///
    /// Returns [`UnfitFilename::TooLong`] if the NFC form exceeds [`MAX_FILENAME_BYTES`],
    /// or the same [`UnfitFilename`] errors as [`Self::parse`].
    pub fn parse_exact_segment(segment: &str) -> Result<Self, UnfitFilename> {
        if segment.len() > MAX_SENT_FILENAME_BYTES {
            return Err(UnfitFilename::TooLong);
        }
        if segment.chars().any(char::is_control) {
            return Err(UnfitFilename::Control);
        }
        if segment.chars().any(is_invisible_or_control) {
            return Err(UnfitFilename::Hidden);
        }
        let nfc: String = segment.nfc().collect();
        if nfc.len() > MAX_FILENAME_BYTES {
            return Err(UnfitFilename::TooLong);
        }
        Self::fitted(&nfc)
    }

    /// The name of a file fvoci writes from a title (a page, a card, a trip), which may
    /// hold anything a person typed: a separator of lines is a space, a control character,
    /// `/` and `\` are `_` (a title is one segment), the characters that show nothing go,
    /// and what is left is composed (NFC) and cut as [`CleanFilename::parse`] cuts.
    /// `None` where nothing of it is left, or `.` or `..`.
    #[must_use]
    pub fn from_title(title: &str) -> Option<Self> {
        let kept: String = title
            .chars()
            .filter_map(|character| match character {
                '\u{2028}' | '\u{2029}' => Some(' '),
                '/' | '\\' => Some('_'),
                character if character.is_control() => Some('_'),
                character if is_invisible_or_control(character) => None,
                character => Some(character),
            })
            .collect();
        // Composed after the invisible characters go, which may join the letters around
        // them (a jamo on each side of a U+200B).
        Self::fitted(&kept.nfc().collect::<String>()).ok()
    }

    /// `name`, in NFC and of one segment, cut to [`MAX_FILENAME_BYTES`] and checked to be
    /// a name.
    fn fitted(name: &str) -> Result<Self, UnfitFilename> {
        let name = cut(name, MAX_FILENAME_BYTES);
        if name.trim().is_empty() {
            return Err(UnfitFilename::Blank);
        }
        if name == "." || name == ".." {
            return Err(UnfitFilename::Dots);
        }
        Ok(Self(name))
    }

    /// The name, as storage keeps it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name, as storage keeps it.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    /// The name as Windows takes it, and so every system: `< > : " / \ | ? *` are `_`, the
    /// spaces and dots at its end go (`_` where nothing but blanks is left), and a name whose stem
    /// (before its first dot, without the spaces at its end) is one Windows keeps for a
    /// device (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, in any case) is
    /// prefixed with `_`, cut again to [`MAX_FILENAME_BYTES`]. The same name each time, and
    /// its own projection.
    #[must_use]
    pub fn windows_safe(&self) -> Self {
        let mapped: String = self
            .0
            .chars()
            .map(|character| {
                if NOT_ON_WINDOWS.contains(&character) {
                    '_'
                } else {
                    character
                }
            })
            .collect();
        let trimmed = mapped.trim_end_matches(WINDOWS_DROPS_AT_END);
        // Nothing but blanks left (`\u{3000}..`) is no name either.
        let name = if trimmed.trim().is_empty() {
            "_"
        } else {
            trimmed
        };
        let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
        if !DEVICES
            .iter()
            .any(|device| stem.eq_ignore_ascii_case(device))
        {
            return Self(name.to_owned());
        }
        // Cut, the name may end in what Windows drops again; it begins with `_`.
        let prefixed = cut(&format!("_{name}"), MAX_FILENAME_BYTES);
        Self(prefixed.trim_end_matches(WINDOWS_DROPS_AT_END).to_owned())
    }

    /// Whether the name is its own Windows projection: one every system takes as it is.
    #[must_use]
    pub fn is_windows_safe(&self) -> bool {
        self.windows_safe() == *self
    }
}

impl FromStr for CleanFilename {
    type Err = UnfitFilename;

    fn from_str(sent: &str) -> Result<Self, Self::Err> {
        Self::parse(sent)
    }
}

impl TryFrom<String> for CleanFilename {
    type Error = UnfitFilename;

    fn try_from(sent: String) -> Result<Self, Self::Error> {
        Self::parse(&sent)
    }
}

impl AsRef<str> for CleanFilename {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CleanFilename {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Whether `path`, parted by `/`, is of names every system takes as they are: each segment
/// a [`CleanFilename`] in NFC that is its own Windows projection. What an archive fvoci
/// writes names its entries by.
#[must_use]
pub fn is_portable_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        CleanFilename::parse(segment)
            .is_ok_and(|clean| clean.as_str() == segment && clean.is_windows_safe())
    })
}

/// `name` cut to at most `most` bytes between graphemes, before its extension, which is
/// kept whole ([`extension_at`]). A grapheme longer than the room left is cut between its
/// characters, so that a name is never cut to nothing.
fn cut(name: &str, most: usize) -> String {
    if name.len() <= most {
        return name.to_owned();
    }
    let (stem, extension) = extension_at(name).map_or((name, ""), |dot| name.split_at(dot));
    let room = most.saturating_sub(extension.len());
    let mut kept = String::with_capacity(most);
    for grapheme in stem.graphemes(true) {
        if kept.len() + grapheme.len() > room {
            break;
        }
        kept.push_str(grapheme);
    }
    if kept.is_empty() {
        for character in stem.chars() {
            if kept.len() + character.len_utf8() > room {
                break;
            }
            kept.push(character);
        }
    }
    kept.push_str(extension);
    kept
}

/// The stem of `name` and the extension a cut keeps whole, as [`CleanFilename`] cuts a name:
/// its last `.`, after something, and one to 16 ASCII letters or digits after it; else
/// `name` and none.
#[must_use]
pub fn split_extension(name: &str) -> (&str, &str) {
    extension_at(name).map_or((name, ""), |dot| name.split_at(dot))
}

/// Where the extension of `name` begins, if it has one a cut keeps: its last `.`, after
/// something, followed by one to [`MAX_KEPT_EXTENSION_BYTES`]` - 1` letters or digits.
fn extension_at(name: &str) -> Option<usize> {
    let dot = name.rfind('.')?;
    let letters = &name[dot + 1..];
    let plain = dot > 0
        && !letters.is_empty()
        && name.len() - dot <= MAX_KEPT_EXTENSION_BYTES
        && letters.bytes().all(|byte| byte.is_ascii_alphanumeric());
    plain.then_some(dot)
}

#[cfg(test)]
mod tests;

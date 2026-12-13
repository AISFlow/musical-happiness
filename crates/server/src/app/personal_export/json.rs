//! JSON in the member's own download: values written whole, and arrays written an item
//! at a time as their pages are read; every string in NFC, as the manifest says.

use std::future::Future;

use fvoci_store::personal_export::CourseIn;
use serde::Serialize;
use unicode_normalization::{IsNormalized, UnicodeNormalization as _, is_nfc_quick};

use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// `value` as compact JSON, its strings in NFC. The text is normalized whole: what
/// stands between its strings is ASCII that no mark composes with, so that each string
/// is normalized as it would be alone.
pub(super) fn to_json(value: &impl Serialize, what: &str) -> Result<Vec<u8>, AppError> {
    serde_json::to_string(value)
        .map(nfc)
        .map_err(|e| AppError::internal(format_args!("{what} json failed: {e}")))
}

/// `value` as indented JSON, its strings in NFC ([`to_json`]).
pub(super) fn to_pretty_json(value: &impl Serialize, what: &str) -> Result<Vec<u8>, AppError> {
    serde_json::to_string_pretty(value)
        .map(nfc)
        .map_err(|e| AppError::internal(format_args!("{what} json failed: {e}")))
}

/// The bytes of `text` in NFC.
fn nfc(text: String) -> Vec<u8> {
    match is_nfc_quick(text.chars()) {
        IsNormalized::Yes => text.into_bytes(),
        IsNormalized::No | IsNormalized::Maybe => text.nfc().collect::<String>().into_bytes(),
    }
}

/// Writes `item` as the next item of an open JSON array of which `written` were
/// written before it, and counts it.
pub(super) async fn write_item(
    writer: &mut ArchiveWriter,
    written: &mut u64,
    item: &impl Serialize,
    what: &str,
) -> Result<(), AppError> {
    if *written > 0 {
        writer.write(b",\n").await?;
    }
    writer.write(&to_json(item, what)?).await?;
    *written += 1;
    Ok(())
}

/// When a JSON array in an entry of its own begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Begin {
    /// At once: an array of none is an entry of `[]`.
    Now,
    /// At its first item: an array of none is no entry at all.
    AtFirst,
}

impl Begin {
    /// How the files of the course records of the courses `course` says begin: at once
    /// of live ones, as every organization's study files are written; at their first
    /// row of those in the trash, as most organizations have none.
    pub(super) const fn of(course: CourseIn) -> Self {
        match course {
            CourseIn::Live => Self::Now,
            CourseIn::Trash => Self::AtFirst,
        }
    }
}

/// A JSON array in an entry of its own, written an item at a time.
pub(super) struct ArrayEntry {
    path: String,
    written: u64,
    begun: bool,
}

impl ArrayEntry {
    /// The array of the entry `path`, begun at its first item.
    pub(super) fn new(path: String) -> Self {
        Self {
            path,
            written: 0,
            begun: false,
        }
    }

    /// Begins the entry, if it was not.
    pub(super) async fn begin(&mut self, writer: &mut ArchiveWriter) -> Result<(), AppError> {
        if !self.begun {
            writer.start_entry(&self.path).await?;
            writer.write(b"[").await?;
            self.begun = true;
        }
        Ok(())
    }

    /// Writes `item` as the next item, beginning the entry before the first.
    pub(super) async fn push(
        &mut self,
        writer: &mut ArchiveWriter,
        item: &impl Serialize,
        what: &str,
    ) -> Result<(), AppError> {
        self.begin(writer).await?;
        write_item(writer, &mut self.written, item, what).await
    }

    /// Ends the array, if it was begun; how many items it holds.
    pub(super) async fn close(self, writer: &mut ArchiveWriter) -> Result<u64, AppError> {
        if self.begun {
            writer.write(b"]\n").await?;
        }
        Ok(self.written)
    }
}

/// Writes the entry `entry_path` as one JSON array of the rows `fetch_page` reads a page
/// of `page_size` at a time, each after the cursor `cursor_of` gives of the last row of
/// the page before, begun as `begin` says; returns how many rows it wrote.
pub(super) async fn write_json_array_entry<T, F, Fut>(
    writer: &mut ArchiveWriter,
    (entry_path, page_size, begin): (&str, i64, Begin),
    mut fetch_page: F,
    mut cursor_of: impl FnMut(&T) -> String,
) -> Result<u64, AppError>
where
    T: Serialize,
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Vec<T>, AppError>>,
{
    let mut entry = ArrayEntry::new(entry_path.to_owned());
    if begin == Begin::Now {
        entry.begin(writer).await?;
    }
    let mut cursor: Option<String> = None;
    loop {
        let page = fetch_page(cursor.clone()).await?;
        if page.is_empty() {
            break;
        }
        let next = page.last().map(&mut cursor_of);
        let done = i64::try_from(page.len()).is_ok_and(|len| len < page_size);
        for item in &page {
            entry.push(writer, item, "export").await?;
        }
        if done {
            break;
        }
        cursor = next;
    }
    entry.close(writer).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{to_json, to_pretty_json};

    /// The text of `course.json`, `trip.json` and the manifest is composed (NFC) as the
    /// manifest says, whatever was stored: an accent typed apart and a syllable typed
    /// as its letters are written as one character each.
    #[test]
    fn what_is_written_is_composed() {
        let decomposed = json!({"title": ["Cafe\u{301}", "\u{1100}\u{1161}"]});
        let written = to_json(&decomposed, "test").expect("written");
        assert_eq!(
            written,
            "{\"title\":[\"Caf\u{e9}\",\"\u{ac00}\"]}".as_bytes()
        );
        let pretty = to_pretty_json(&decomposed, "test").expect("written");
        let pretty = String::from_utf8(pretty).expect("UTF-8");
        assert!(
            pretty.contains("Caf\u{e9}")
                && pretty.contains('\u{ac00}')
                && !pretty.contains('\u{301}'),
            "{pretty}"
        );
    }
}

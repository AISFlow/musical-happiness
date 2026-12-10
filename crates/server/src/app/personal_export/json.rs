//! JSON in the member's own download: values written whole, and arrays written an item
//! at a time as their pages are read; every string in NFC, as the manifest says.

use std::future::Future;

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

/// Writes the entry `entry_path` as one JSON array of the rows `fetch_page` reads a page
/// of `page_size` at a time, each after the cursor `cursor_of` gives of the last row of
/// the page before; returns how many rows it wrote.
pub(super) async fn write_json_array_entry<T, F, Fut>(
    writer: &mut ArchiveWriter,
    (entry_path, page_size): (&str, i64),
    mut fetch_page: F,
    mut cursor_of: impl FnMut(&T) -> String,
) -> Result<u64, AppError>
where
    T: Serialize,
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Result<Vec<T>, AppError>>,
{
    writer.start_entry(entry_path).await?;
    writer.write(b"[").await?;
    let mut cursor: Option<String> = None;
    let mut total: u64 = 0;
    loop {
        let page = fetch_page(cursor.clone()).await?;
        if page.is_empty() {
            break;
        }
        let next = page.last().map(&mut cursor_of);
        let done = i64::try_from(page.len()).is_ok_and(|len| len < page_size);
        for item in &page {
            write_item(writer, &mut total, item, "export").await?;
        }
        if done {
            break;
        }
        cursor = next;
    }
    writer.write(b"]\n").await?;
    Ok(total)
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

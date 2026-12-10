//! JSON in the member's own download: values written whole, and arrays written an item
//! at a time as their pages are read.

use std::future::Future;

use serde::Serialize;

use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// `value` as compact JSON.
pub(super) fn to_json(value: &impl Serialize, what: &str) -> Result<Vec<u8>, AppError> {
    serde_json::to_vec(value)
        .map_err(|e| AppError::internal(format_args!("{what} json failed: {e}")))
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
/// of [`super::study::STREAM_PAGE_SIZE`] at a time, each after the cursor `cursor_of`
/// gives of the last row of the page before; returns how many rows it wrote.
pub(super) async fn write_json_array_entry<T, F, Fut>(
    writer: &mut ArchiveWriter,
    entry_path: &str,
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
        let done = i64::try_from(page.len()).is_ok_and(|len| len < super::study::STREAM_PAGE_SIZE);
        for item in &page {
            if total > 0 {
                writer.write(b",\n").await?;
            }
            let bytes = serde_json::to_vec(item)
                .map_err(|e| AppError::internal(format_args!("export json failed: {e}")))?;
            writer.write(&bytes).await?;
            total += 1;
        }
        if done {
            break;
        }
        cursor = next;
    }
    writer.write(b"]\n").await?;
    Ok(total)
}

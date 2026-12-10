//! A container's blocks of one type, read a page at a time for the member's own
//! download, so that what it holds at once is one page however many there are.

use fvoci_model::{Block, BlockType};

use crate::app::App;
use crate::error::AppError;

/// Page size for streaming container blocks (cards/pages/entries) in bounded RAM.
pub(super) const BLOCK_EXPORT_PAGE_SIZE: i64 = 200;

/// The live blocks of `kind` of one container in the order they were made
/// (`created_at`, then `id`), a page of [`BLOCK_EXPORT_PAGE_SIZE`] at a time.
#[derive(Debug)]
pub(super) struct BlockPages<'a> {
    container_id: &'a str,
    kind: BlockType,
    /// The last block of the page before, where the next page starts after it.
    after: Option<(i64, String)>,
    /// Whether the page before was the last one.
    done: bool,
}

impl<'a> BlockPages<'a> {
    pub(super) fn new(container_id: &'a str, kind: BlockType) -> Self {
        Self {
            container_id,
            kind,
            after: None,
            done: false,
        }
    }

    /// The next page, read through `app` (the organization of the container), or none
    /// after the last.
    pub(super) async fn next(&mut self, app: &App) -> Result<Option<Vec<Block>>, AppError> {
        if self.done {
            return Ok(None);
        }
        let after = self.after.as_ref().map(|(at, id)| (*at, id.as_str()));
        let page = app
            .store()
            .blocks_for_container_page(self.container_id, self.kind, after, BLOCK_EXPORT_PAGE_SIZE)
            .await?;
        self.done = i64::try_from(page.len()).is_ok_and(|len| len < BLOCK_EXPORT_PAGE_SIZE);
        let Some(last) = page.last() else {
            return Ok(None);
        };
        self.after = Some((last.created_at, last.id.clone()));
        Ok(Some(page))
    }
}

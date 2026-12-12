//! The comments the member wrote, in the folder of the container they are in: those on
//! its cards, pages and units in `comments.json`, each with the block it is on and its
//! body as the contract has it, and the messages they wrote in its inline comment
//! threads in `inline-comments.json`, without the text a thread quotes, which is the
//! commented block's. A file is written only when it holds something: a folder of no
//! comment of theirs has none.

use fvoci_model::{BlockType, Body};
use serde::Serialize;

use super::Space;
use super::frame::Frame;
use super::json::write_item;
use super::pages::{BlockPages, Written};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// How many inline comment messages a page holds.
const INLINE_PAGE_SIZE: i64 = 500;

/// What the download counts of the member's comments in one container.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CommentCount {
    pub(super) comments: u64,
    pub(super) inline_comments: u64,
}

impl CommentCount {
    /// How many files they were written in.
    pub(super) fn files(self) -> u64 {
        u64::from(self.comments > 0) + u64::from(self.inline_comments > 0)
    }
}

/// A comment in `comments.json`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommentLine<'a> {
    id: &'a str,
    /// The card, page or unit it is on.
    parent_id: &'a str,
    created_at: i64,
    updated_at: i64,
    body: Option<&'a Body>,
}

/// A JSON array in an entry of its own, begun at its first item: an array of none is no
/// entry at all.
struct ArrayEntry {
    path: String,
    written: u64,
}

impl ArrayEntry {
    fn new(path: String) -> Self {
        Self { path, written: 0 }
    }

    /// Writes `item` as the next item, beginning the entry before the first.
    async fn push(
        &mut self,
        writer: &mut ArchiveWriter,
        item: &impl Serialize,
        what: &str,
    ) -> Result<(), AppError> {
        if self.written == 0 {
            writer.start_entry(&self.path).await?;
            writer.write(b"[").await?;
        }
        write_item(writer, &mut self.written, item, what).await
    }

    /// Ends the array, if it was begun; how many items it holds.
    async fn close(self, writer: &mut ArchiveWriter) -> Result<u64, AppError> {
        if self.written > 0 {
            writer.write(b"]\n").await?;
        }
        Ok(self.written)
    }
}

impl App {
    /// Writes the comments the member wrote in the container `container_id` (of the
    /// workspace `space`) into the folder `folder`: the comment blocks a page at a time
    /// ([`BlockPages`], which of a container they no longer read gives those they wrote
    /// last too), then the inline comment messages a page at a time, which are their
    /// own text alone, each page while the container is still held. What was written so
    /// far if it stops being held.
    pub(super) async fn archive_comments(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container_id, frame): (&str, &mut Frame),
        folder: &str,
    ) -> Result<Written<CommentCount>, AppError> {
        let mut count = CommentCount::default();
        let mut comments = ArrayEntry::new(format!("{folder}/comments.json"));
        let mut pages = BlockPages::new(space, container_id, BlockType::Comment, frame);
        while let Some(page) = pages.next(self).await? {
            for block in &page {
                let line = CommentLine {
                    id: &block.id,
                    parent_id: &block.parent_id,
                    created_at: block.created_at,
                    updated_at: block.updated_at,
                    body: block.body.as_ref(),
                };
                comments.push(writer, &line, "comment").await?;
            }
        }
        count.comments = comments.close(writer).await?;
        if pages.stopped() {
            return Ok(pages.written(count));
        }
        let (run, workspace_id) = (space.run, space.reader.workspace_id);
        let mut inline = ArrayEntry::new(format!("{folder}/inline-comments.json"));
        let mut after: Option<String> = None;
        let mut whole = true;
        loop {
            if run.holds(self, workspace_id, container_id).await?.is_none() {
                whole = false;
                break;
            }
            let page = self
                .store()
                .export_user_inline_comments_page(
                    run.user_id(),
                    container_id,
                    after.as_deref(),
                    INLINE_PAGE_SIZE,
                )
                .await?;
            for message in &page {
                inline.push(writer, message, "inline comment").await?;
            }
            match page.last() {
                Some(last) if i64::try_from(page.len()).is_ok_and(|n| n == INLINE_PAGE_SIZE) => {
                    after = Some(last.id.clone());
                }
                _ => break,
            }
        }
        count.inline_comments = inline.close(writer).await?;
        Ok(Written { count, whole })
    }
}

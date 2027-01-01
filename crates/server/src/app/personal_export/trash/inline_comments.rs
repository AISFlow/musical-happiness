//! `inline-comments.json` of a container: the inline comment messages the member wrote
//! on its blocks in the trash.

use super::super::Space;
use super::super::json::ArrayEntry;
use super::super::manifest::ExportCounts;
use super::super::pages::Written;
use super::target::{Place, ResolveOutcome, Target};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// Page size for streaming trashed-block inline comments.
const TRASHED_INLINE_PAGE_SIZE: i64 = 500;

impl App {
    /// Streams `{folder}/inline-comments.json` for inline comment messages the member
    /// wrote on trashed blocks of `target`, resolving `target` lazily on the first row.
    pub(super) async fn write_trashed_inline_comments(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (place, target): (&mut Place<'_>, &mut Target<'_>),
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let mut entry: Option<ArrayEntry> = None;
        let mut after: Option<String> = None;
        let mut whole = true;
        'pages: loop {
            let Some(frame) = place.held(self, space, target.container_id).await? else {
                whole = false;
                break;
            };
            let page = self
                .store()
                .export_user_trashed_inline_comments_page(
                    space.run.user_id(),
                    target.container_id,
                    after.as_deref(),
                    TRASHED_INLINE_PAGE_SIZE,
                )
                .await?;
            for message in &page {
                if entry.is_none() {
                    match target.resolve(self, space, place, frame).await? {
                        ResolveOutcome::Ready => {}
                        ResolveOutcome::Narrowed => target.resolve_withheld(space),
                        ResolveOutcome::Stopped => {
                            whole = false;
                            break 'pages;
                        }
                    }
                    if let Some((folder, _)) = target.head() {
                        entry = Some(ArrayEntry::new(format!("{folder}/inline-comments.json")));
                    }
                }
                if let Some(array) = &mut entry {
                    array
                        .push(writer, message, "trashed inline comment")
                        .await?;
                }
            }
            match page.last() {
                Some(last)
                    if i64::try_from(page.len()).is_ok_and(|n| n == TRASHED_INLINE_PAGE_SIZE) =>
                {
                    after = Some(last.id.clone());
                }
                _ => break,
            }
        }
        let written = match entry {
            Some(array) => array.close(writer).await?,
            None => 0,
        };
        counts.trash.add_inline_comments(written);
        Ok(Written {
            count: u64::from(written > 0),
            whole,
        })
    }
}

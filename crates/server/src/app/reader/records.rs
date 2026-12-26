//! What the reader keeps, as its members read and change it: the feeds and their items,
//! the highlights, changed by their author alone, and the FSRS card of a highlight.
//!
//! An item, a feed, its title and folder, and the marks of an item (read, starred,
//! archived, its tags) are the workspace's: any member changes them. A feed is ended
//! and an item deleted by whom saved it or by an administrator of the workspace.

use fvoci_model::WorkspaceRole;
use fvoci_model::fsrs::{CreateFsrsCard, FsrsCardKind, FsrsSourceAnchor, FsrsSourceKind};
use fvoci_model::reader::{
    CreateHighlightCard, CreateReaderHighlight, PatchReaderFeed, PatchReaderHighlight,
    PatchReaderItem, ReaderFeed, ReaderFeedList, ReaderHighlight, ReaderHighlightCard, ReaderItem,
    ReaderItemDetail, ReaderItemFilter, ReaderItemPage, plain_line,
};

use super::super::App;
use super::super::fsrs::require_readable_linked_container;
use crate::error::{AppError, OrMissing as _};

/// The most characters of the passage an anchor of a card quotes.
const ANCHOR_QUOTE_CHARS: usize = 500;

impl App {
    /// The workspace's feeds and the counts of its items.
    ///
    /// # Errors
    ///
    /// Returns the store's errors.
    pub async fn reader_feeds(&self, workspace_id: &str) -> Result<ReaderFeedList, AppError> {
        Ok(self.store().reader_feed_list(workspace_id).await?)
    }

    /// Renames a feed of the workspace, or moves it to another folder.
    ///
    /// # Errors
    ///
    /// Returns 400 for a title or a folder that is not one, 404 for no such feed.
    pub async fn patch_reader_feed(
        &self,
        (workspace_id, feed_id): (&str, &str),
        patch: &PatchReaderFeed,
    ) -> Result<ReaderFeed, AppError> {
        let (title, folder) = patch.check()?;
        let now = self.schedule_now_millis();
        let names = (title.as_deref(), folder.as_deref());
        Ok(self
            .store()
            .patch_reader_feed((workspace_id, feed_id), names, now)
            .await?)
    }

    /// Ends the workspace's subscription to a feed, for whom subscribed or an
    /// administrator. Its entries stay.
    ///
    /// # Errors
    ///
    /// Returns 403 for anybody else, 404 for no such feed.
    pub async fn delete_reader_feed(
        &self,
        (workspace_id, user_id): (&str, &str),
        feed_id: &str,
    ) -> Result<(), AppError> {
        let feed = self.store().reader_feed(workspace_id, feed_id).await?.feed;
        if feed.created_by.as_deref() != Some(user_id)
            && !self.is_admin(workspace_id, user_id).await?
        {
            return Err(AppError::forbidden(
                "only whom subscribed or an administrator ends a subscription",
            ));
        }
        Ok(self
            .store()
            .delete_reader_feed(workspace_id, feed_id)
            .await?)
    }

    /// A page of the workspace's items.
    ///
    /// # Errors
    ///
    /// Returns 422 if a search of their text did not end in its time.
    pub async fn reader_items(
        &self,
        workspace_id: &str,
        filter: &ReaderItemFilter,
    ) -> Result<ReaderItemPage, AppError> {
        self.store()
            .reader_items(workspace_id, filter)
            .await?
            .ok_or_else(|| {
                AppError::unprocessable_entity(
                    "the search took too long: ask for fewer or longer words",
                )
            })
    }

    /// Asks that the workspace subscribes to the feed `feed_id`.
    ///
    /// # Errors
    ///
    /// Returns 404 for no such feed.
    pub(crate) async fn require_reader_feed(
        &self,
        workspace_id: &str,
        feed_id: &str,
    ) -> Result<(), AppError> {
        let feed = self.store().reader_feed(workspace_id, feed_id).await;
        feed.map(|_| ()).or_missing("reader feed")
    }

    /// The highlights of the items `item_ids` in their order as `user_id` sees them,
    /// without the items' text, and whether there are more: at most `most` of them, and
    /// of their text.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub(crate) async fn reader_highlights_of(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_ids: &[&str],
        most: (u32, u32),
    ) -> Result<(Vec<ReaderHighlight>, bool), AppError> {
        Ok(self
            .store()
            .reader_highlights_of((workspace_id, user_id), item_ids, most)
            .await?)
    }

    /// One item with its snapshot and its highlights.
    ///
    /// # Errors
    ///
    /// Returns 404 for no such item.
    pub async fn reader_item(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_id: &str,
    ) -> Result<ReaderItemDetail, AppError> {
        Ok(self
            .store()
            .reader_item(workspace_id, item_id, user_id)
            .await?)
    }

    /// Marks or tags an item.
    ///
    /// # Errors
    ///
    /// Returns 400 for tags that are not, 404 for no such item.
    pub async fn patch_reader_item(
        &self,
        workspace_id: &str,
        item_id: &str,
        patch: &PatchReaderItem,
    ) -> Result<ReaderItem, AppError> {
        let change = patch.check()?;
        let now = self.schedule_now_millis();
        Ok(self
            .store()
            .patch_reader_item((workspace_id, item_id), &change, now)
            .await?)
    }

    /// Deletes an item and its highlights, for whom saved it or an administrator.
    ///
    /// # Errors
    ///
    /// Returns 403 for anybody else, 404 for no such item.
    pub async fn delete_reader_item(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_id: &str,
    ) -> Result<(), AppError> {
        let item = self
            .store()
            .reader_item_summary(workspace_id, item_id)
            .await?;
        if item.saved_by.as_deref() != Some(user_id)
            && !self.is_admin(workspace_id, user_id).await?
        {
            return Err(AppError::forbidden(
                "only whom saved it or an administrator deletes an item",
            ));
        }
        Ok(self
            .store()
            .delete_reader_item(workspace_id, item_id)
            .await?)
    }

    /// Marks a passage of an item.
    ///
    /// # Errors
    ///
    /// Returns 400 for a passage that is not one, 404 for no such item.
    pub async fn add_reader_highlight(
        &self,
        (workspace_id, user_id): (&str, &str),
        item_id: &str,
        request: &CreateReaderHighlight,
    ) -> Result<ReaderHighlight, AppError> {
        let new = request.check()?;
        let now = self.schedule_now_millis();
        Ok(self
            .store()
            .add_reader_highlight((workspace_id, item_id, user_id), &new, now)
            .await?)
    }

    /// Changes the note or the color of a highlight of the caller.
    ///
    /// # Errors
    ///
    /// Returns 403 for another's highlight, 404 for no such highlight.
    pub async fn patch_reader_highlight(
        &self,
        (workspace_id, user_id): (&str, &str),
        (item_id, highlight_id): (&str, &str),
        patch: &PatchReaderHighlight,
    ) -> Result<ReaderHighlight, AppError> {
        let change = patch.check()?;
        let ids = (workspace_id, item_id, highlight_id);
        self.own_highlight(ids, user_id).await?;
        let now = self.schedule_now_millis();
        Ok(self
            .store()
            .patch_reader_highlight(ids, user_id, &change, now)
            .await?)
    }

    /// Deletes a highlight of the caller; a card made of it stays theirs.
    ///
    /// # Errors
    ///
    /// Returns 403 for another's highlight, 404 for no such highlight.
    pub async fn delete_reader_highlight(
        &self,
        (workspace_id, user_id): (&str, &str),
        (item_id, highlight_id): (&str, &str),
    ) -> Result<(), AppError> {
        let ids = (workspace_id, item_id, highlight_id);
        self.own_highlight(ids, user_id).await?;
        Ok(self.store().delete_reader_highlight(ids, user_id).await?)
    }

    /// Makes the caller's FSRS card of a highlight of theirs, once: asked again, the
    /// card made is answered (`created` false). It names the highlight as its source,
    /// so that the card leads back to it.
    ///
    /// # Errors
    ///
    /// Returns 403 for another's highlight or a plan without FSRS (`plan_limit`), 404
    /// for no such highlight or a deck the caller does not read, 400 for a card that
    /// is not one.
    pub async fn make_reader_highlight_card(
        &self,
        (workspace_id, user_id): (&str, &str),
        (item_id, highlight_id): (&str, &str),
        request: &CreateHighlightCard,
    ) -> Result<ReaderHighlightCard, AppError> {
        let ids = (workspace_id, item_id, highlight_id);
        let highlight = self.own_highlight(ids, user_id).await?;
        if let Some(deck_id) = request.deck_container_id.as_deref() {
            require_readable_linked_container(self, user_id, deck_id, "deck container").await?;
        }
        let title = self
            .store()
            .reader_item_summary(workspace_id, item_id)
            .await?
            .title;
        let new = card_request(&highlight, &title, request).check_request()?;
        let now = self.schedule_now_millis();
        let made = self
            .store()
            .make_reader_highlight_card(ids, user_id, &new, now)
            .await?;
        Ok(ReaderHighlightCard {
            highlight: made.highlight,
            card: made.card.into_view(now),
            created: made.created,
        })
    }

    /// The highlight, if it is the caller's.
    async fn own_highlight(
        &self,
        ids: (&str, &str, &str),
        user_id: &str,
    ) -> Result<ReaderHighlight, AppError> {
        let highlight = self.store().reader_highlight(ids, user_id).await?;
        if !highlight.mine {
            return Err(AppError::forbidden("only its author changes a highlight"));
        }
        Ok(highlight)
    }

    async fn is_admin(&self, workspace_id: &str, user_id: &str) -> Result<bool, AppError> {
        let role = self.actor(user_id, workspace_id).await?.workspace;
        Ok(role == Some(WorkspaceRole::Admin))
    }
}

/// The card a highlight makes, as asked: `qa` asks the note (or the title) and answers
/// the passage; `cloze` hides the passage, the title on its back.
fn card_request(
    highlight: &ReaderHighlight,
    title: &str,
    request: &CreateHighlightCard,
) -> CreateFsrsCard {
    let quote = &highlight.quote_text;
    let (front, back) = match request.card_kind {
        FsrsCardKind::Qa => {
            let asked = if highlight.note.trim().is_empty() {
                title
            } else {
                &highlight.note
            };
            (asked.to_owned(), quote.clone())
        }
        FsrsCardKind::Cloze => (
            format!("{{{{c1::{}}}}}", cloze_safe(quote)),
            title.to_owned(),
        ),
    };
    CreateFsrsCard {
        deck_container_id: request.deck_container_id.clone(),
        card_kind: request.card_kind,
        front: request.front.clone().unwrap_or(front),
        back: request.back.clone().unwrap_or(back),
        cloze_index: Some(1),
        tags: Vec::new(),
        source: Some(FsrsSourceAnchor {
            kind: FsrsSourceKind::Reader,
            container_id: None,
            target_id: highlight.item_id.clone(),
            page_number: None,
            section_anchor: format!("hl-{}", highlight.id),
            quote: plain_line(quote, ANCHOR_QUOTE_CHARS),
        }),
    }
}

/// A passage that cannot end or split the deletion it is put in: no `{{`, `}}` or `::`,
/// and no `}` or `:` at its edges, where it would make one with the deletion's own.
fn cloze_safe(quote: &str) -> String {
    let mut safe = quote.to_owned();
    for (from, to) in [("{{", "{ {"), ("}}", "} }"), ("::", ": :")] {
        while safe.contains(from) {
            safe = safe.replace(from, to);
        }
    }
    if safe.starts_with(':') {
        safe.insert(0, ' ');
    }
    if safe.ends_with(['}', ':']) {
        safe.push(' ');
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::cloze_safe;

    #[test]
    fn a_passage_cannot_end_or_split_its_deletion() {
        for (quote, safe) in [
            ("plain", "plain"),
            ("{{c2::x}}", "{ {c2: :x} } "),
            ("f(x) = {a}", "f(x) = {a} "),
            (":x:", " :x: "),
            ("a}}}b", "a} } }b"),
            ("a::::b", "a: : : :b"),
        ] {
            assert_eq!(cloze_safe(quote), safe, "{quote}");
            let front = format!("{{{{c1::{}}}}}", cloze_safe(quote));
            assert_eq!(front.matches("}}").count(), 1, "{front}");
            assert_eq!(front.matches("::").count(), 1, "{front}");
        }
    }
}

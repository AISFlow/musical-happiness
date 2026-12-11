//! The FSRS card a member makes of a highlight of theirs: one card for a highlight,
//! made once however often it is asked for, under the learner's plan and cap.

use fvoci_model::fsrs::NewFsrsCard;
use fvoci_model::is_id;
use fvoci_model::reader::HighlightCarded;

use super::highlights::highlight;
use crate::Store;
use crate::courses::fsrs::fetch_owned_card;
use crate::courses::fsrs::write::{check_card_cap, hold_live_learner, insert_card_row};
use crate::db::{Id, Time};
use crate::entitlements::require_fsrs;
use crate::error::StoreError;

impl Store {
    /// Makes `new` the card of the highlight of `user_id`, unless the highlight names a
    /// card of theirs already: that one is answered (`created` false). The learner is
    /// held first (`hold_live_learner`), so two asks of one learner at once are one
    /// after the other, and the second finds the first's card.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item has no such highlight of theirs,
    /// [`StoreError::OverPlan`] if the plan does not let them make cards, and
    /// [`StoreError::Refused`] past their cap of cards.
    pub async fn make_reader_highlight_card(
        &self,
        (workspace_id, item_id, highlight_id): (&str, &str, &str),
        user_id: &str,
        new: &NewFsrsCard,
        now: i64,
    ) -> Result<HighlightCarded, StoreError> {
        if ![workspace_id, item_id, highlight_id, user_id]
            .into_iter()
            .all(is_id)
        {
            return Err(StoreError::not_found("reader highlight"));
        }
        let ids = (workspace_id, item_id, highlight_id);
        self.transaction(async |scope| {
            let org = scope.org()?;
            hold_live_learner(scope, workspace_id, user_id, org.clone()).await?;
            require_fsrs(scope).await?;
            let marked = highlight(scope, ids, user_id, org.clone()).await?;
            if !marked.mine {
                return Err(StoreError::not_found("reader highlight"));
            }
            if let Some(card_id) = marked.fsrs_card_id.as_deref() {
                let card = fetch_owned_card(scope, workspace_id, user_id, card_id, org).await?;
                return Ok(HighlightCarded {
                    highlight: marked,
                    card,
                    created: false,
                });
            }
            check_card_cap(scope, workspace_id, user_id, org.clone(), 1).await?;
            let card = insert_card_row(scope, (workspace_id, user_id), org.clone(), new, None, now)
                .await?;
            let mut sql = scope.sql("UPDATE reader_highlights SET fsrs_card_id = ");
            sql.changing_no_access()
                .bind(Id(&card.id))
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE id = ", Id(highlight_id))
                .push_bind(" AND item_id = ", Id(item_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND created_by = ", Id(user_id))
                .push_bind(" AND org_id = ", org.clone());
            scope.execute(sql).await?;
            let highlight = highlight(scope, ids, user_id, org).await?;
            Ok(HighlightCarded {
                highlight,
                card,
                created: true,
            })
        })
        .await
    }

    /// The title of an item of the workspace, for the jump from a card made of it.
    /// `None` if the workspace has no such item.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn reader_item_title(
        &self,
        workspace_id: &str,
        item_id: &str,
    ) -> Result<Option<String>, StoreError> {
        if !is_id(workspace_id) || !is_id(item_id) {
            return Ok(None);
        }
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT title FROM reader_items WHERE id = ");
            sql.bind(Id(item_id))
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(" AND org_id = ", org);
            scope.first::<String>(sql).await
        })
        .await
    }
}

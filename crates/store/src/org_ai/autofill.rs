//! Bounded recent card comments lookup for board AI property autofill.

use std::collections::HashMap;

use fvoci_model::BlockType;
use fvoci_model::ai::{AI_AUTOFILL_COMMENT_MAX_CHARS, AI_AUTOFILL_COMMENTS_MAX};

use crate::Store;
use crate::db::Id;
use crate::error::StoreError;

impl Store {
    /// Reads up to `per_card_limit` (clamped to [`AI_AUTOFILL_COMMENTS_MAX`]) most recent
    /// live comment plain texts for each card in `card_ids` belonging to `board_id`,
    /// ordered chronologically (oldest of the recent window first) per card.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for an unscoped handle and
    /// [`StoreError::Database`] if the query fails.
    pub async fn recent_card_comments(
        &self,
        board_id: &str,
        card_ids: &[String],
        per_card_limit: usize,
    ) -> Result<HashMap<String, Vec<String>>, StoreError> {
        let per_card = per_card_limit.min(AI_AUTOFILL_COMMENTS_MAX);
        if card_ids.is_empty() || per_card == 0 {
            return Ok(HashMap::new());
        }
        let max_chars = i64::try_from(AI_AUTOFILL_COMMENT_MAX_CHARS + 1).unwrap_or(501);
        let limit_i64 = i64::try_from(per_card).unwrap_or(10);
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let mut sql = scope.sql("SELECT parent_id, SUBSTR(comment_text, 1, ");
            sql.bind(max_chars)
                .push(
                    "::integer) FROM (SELECT parent_id, COALESCE(NULLIF(body_text, ''), title) AS comment_text, \
                     created_at, id, \
                     ROW_NUMBER() OVER (PARTITION BY parent_id ORDER BY created_at DESC, id DESC) AS rn \
                     FROM blocks WHERE org_id = ",
                )
                .bind(org)
                .push_bind(" AND container_id = ", Id(board_id))
                .push_bind(" AND type = ", BlockType::Comment.as_str())
                .push(" AND parent_id IN (")
                .bind_list(card_ids.iter().map(|id| Id(id)))
                .push(")) AS ranked WHERE rn <= ")
                .bind(limit_i64)
                .push(" ORDER BY parent_id, created_at ASC, id ASC");

            let mut by_card: HashMap<String, Vec<String>> = HashMap::with_capacity(card_ids.len());
            for row in scope.fetch_all(sql).await? {
                let parent_id = row.id(0)?;
                let text = row.text(1)?;
                if !text.trim().is_empty() {
                    by_card.entry(parent_id).or_default().push(text);
                }
            }
            Ok(by_card)
        })
        .await
    }
}

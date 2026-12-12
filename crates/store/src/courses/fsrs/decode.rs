//! `FromRow` decoders for `fsrs_cards` and `fsrs_review_logs`.

use fvoci_model::fsrs::{
    FsrsCard, FsrsCardKind, FsrsRating, FsrsReviewLog, FsrsSourceAnchor, FsrsSourceKind, FsrsState,
};

use crate::db::{FromRow, Row};
use crate::error::StoreError;

impl FromRow for FsrsCard {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let card_kind =
            row.text(3)?
                .parse::<FsrsCardKind>()
                .map_err(|error| StoreError::Corrupt {
                    column: "fsrs_cards.card_kind",
                    reason: error.to_string(),
                })?;
        let tags: Vec<String> = row.json_as(7, "fsrs_cards.tags")?;
        let source = decode_source(row)?;
        let state =
            FsrsState::from_code(row.smallint(14)?).map_err(|error| StoreError::Corrupt {
                column: "fsrs_cards.state",
                reason: error.to_string(),
            })?;
        Ok(Self {
            id: row.id(0)?,
            workspace_id: row.id(1)?,
            deck_container_id: row.opt_id(2)?,
            card_kind,
            front: row.text(4)?,
            back: row.text(5)?,
            cloze_index: row.int32(6)?,
            tags,
            source,
            state,
            stability: row.float(15)?,
            difficulty: row.float(16)?,
            elapsed_days: row.float(17)?,
            scheduled_days: row.float(18)?,
            reps: row.int32(19)?,
            lapses: row.int32(20)?,
            due_at: row.time(21)?,
            last_review_at: row.opt_time(22)?,
            created_at: row.time(23)?,
            updated_at: row.time(24)?,
        })
    }
}

impl FromRow for FsrsReviewLog {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let rating =
            FsrsRating::from_code(row.smallint(2)?).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.rating",
                reason: error.to_string(),
            })?;
        let state_before =
            FsrsState::from_code(row.smallint(3)?).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.state_before",
                reason: error.to_string(),
            })?;
        let state_after =
            FsrsState::from_code(row.smallint(4)?).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.state_after",
                reason: error.to_string(),
            })?;
        Ok(Self {
            id: row.id(0)?,
            card_id: row.id(1)?,
            rating,
            state_before,
            state_after,
            stability_before: row.float(5)?,
            stability_after: row.float(6)?,
            difficulty_before: row.float(7)?,
            difficulty_after: row.float(8)?,
            elapsed_days: row.float(9)?,
            scheduled_days: row.float(10)?,
            reviewed_at: row.time(11)?,
        })
    }
}

fn decode_source(row: &Row) -> Result<Option<FsrsSourceAnchor>, StoreError> {
    let Some(kind_raw) = row.opt_text(8)? else {
        return Ok(None);
    };
    let kind = kind_raw
        .parse::<FsrsSourceKind>()
        .map_err(|error| StoreError::Corrupt {
            column: "fsrs_cards.source_kind",
            reason: error.to_string(),
        })?;
    let target_id = row.opt_text(10)?.ok_or_else(|| StoreError::Corrupt {
        column: "fsrs_cards.source_target_id",
        reason: "source_target_id missing when source_kind is set".to_owned(),
    })?;
    Ok(Some(FsrsSourceAnchor {
        kind,
        container_id: row.opt_id(9)?,
        target_id,
        page_number: row.opt_int32(11)?,
        section_anchor: row.text(12)?,
        quote: row.text(13)?,
    }))
}

pub(super) fn decode_u64(value: i64, column: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of u64 range"),
    })
}

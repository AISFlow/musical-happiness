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
        let tags = decode_tags(&row.json(7, "fsrs_cards.tags")?)?;
        let source = decode_source(row)?;
        let state_raw = decode_i16(row.int(14)?, "fsrs_cards.state")?;
        let state = FsrsState::from_code(state_raw).map_err(|error| StoreError::Corrupt {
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
            cloze_index: decode_i32(row.int(6)?, "fsrs_cards.cloze_index")?,
            tags,
            source,
            state,
            stability: row.float(15)?,
            difficulty: row.float(16)?,
            elapsed_days: row.float(17)?,
            scheduled_days: row.float(18)?,
            reps: decode_i32(row.int(19)?, "fsrs_cards.reps")?,
            lapses: decode_i32(row.int(20)?, "fsrs_cards.lapses")?,
            due_at: row.time(21)?,
            last_review_at: row.opt_time(22)?,
            created_at: row.time(23)?,
            updated_at: row.time(24)?,
        })
    }
}

impl FromRow for FsrsReviewLog {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let rating_raw = decode_i16(row.int(2)?, "fsrs_review_logs.rating")?;
        let rating = FsrsRating::from_code(rating_raw).map_err(|error| StoreError::Corrupt {
            column: "fsrs_review_logs.rating",
            reason: error.to_string(),
        })?;
        let state_before_raw = decode_i16(row.int(3)?, "fsrs_review_logs.state_before")?;
        let state_before =
            FsrsState::from_code(state_before_raw).map_err(|error| StoreError::Corrupt {
                column: "fsrs_review_logs.state_before",
                reason: error.to_string(),
            })?;
        let state_after_raw = decode_i16(row.int(4)?, "fsrs_review_logs.state_after")?;
        let state_after =
            FsrsState::from_code(state_after_raw).map_err(|error| StoreError::Corrupt {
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

fn decode_tags(value: &serde_json::Value) -> Result<Vec<String>, StoreError> {
    let items = value.as_array().ok_or_else(|| StoreError::Corrupt {
        column: "fsrs_cards.tags",
        reason: "tags must be a JSON array".to_owned(),
    })?;
    let mut tags = Vec::with_capacity(items.len());
    for item in items {
        let tag = item.as_str().ok_or_else(|| StoreError::Corrupt {
            column: "fsrs_cards.tags",
            reason: "tag entry must be a string".to_owned(),
        })?;
        tags.push(tag.to_owned());
    }
    Ok(tags)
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
    let page_number = row
        .opt_int(11)?
        .map(|val| decode_i32(val, "fsrs_cards.source_page_number"))
        .transpose()?;
    Ok(Some(FsrsSourceAnchor {
        kind,
        container_id: row.opt_id(9)?,
        target_id,
        page_number,
        section_anchor: row.text(12)?,
        quote: row.text(13)?,
    }))
}

fn decode_i16(value: i64, column: &'static str) -> Result<i16, StoreError> {
    i16::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of i16 range"),
    })
}

fn decode_i32(value: i64, column: &'static str) -> Result<i32, StoreError> {
    i32::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of i32 range"),
    })
}

pub(super) fn decode_u64(value: i64, column: &'static str) -> Result<u64, StoreError> {
    u64::try_from(value).map_err(|_| StoreError::Corrupt {
        column,
        reason: format!("value {value} out of u64 range"),
    })
}

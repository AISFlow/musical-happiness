//! Row decoding and card-block construction helpers for `board_card_templates`.

use fvoci_model::board_template::{
    BoardCardTemplate, TemplateRecurrence, TemplateRecurrenceKind, TemplateSkip,
    card_icon_for_template,
};
use fvoci_model::{
    Block, BlockType, Body, CARD_ICON_FIELD, CARD_VALUES_FIELD, Container, JsonMap, new_id,
};
use serde_json::Value;

use crate::db::Row;
use crate::error::StoreError;

/// Select columns of `board_card_templates` in canonical row order.
pub(super) const TEMPLATE_COLUMNS: &str = "id, workspace_id, board_id, name, icon, \
     title_pattern, default_properties, body_markdown, is_default, recurrence_kind, \
     recurrence_day, recurrence_time, recurrence_tz, next_run_at, created_by, \
     created_at, updated_at, skipped_at, skip_reason";

pub(super) fn build_card_block(
    board: &Container,
    template: &BoardCardTemplate,
    title: String,
    parent_id: String,
    properties: JsonMap,
    body: Option<Body>,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(
        CARD_ICON_FIELD.to_owned(),
        Value::String(card_icon_for_template(&template.icon)),
    );
    fields.insert(CARD_VALUES_FIELD.to_owned(), Value::Object(properties));
    Block {
        id: new_id(),
        container_id: board.id.clone(),
        parent_id,
        block_type: BlockType::Card,
        title,
        fields,
        body,
        ..Block::default()
    }
}

pub(super) fn template_from_row(row: &Row) -> Result<BoardCardTemplate, StoreError> {
    let recurrence = match row.opt_text(9)? {
        None => None,
        Some(kind_raw) => {
            let kind: TemplateRecurrenceKind =
                kind_raw.parse().map_err(|_| StoreError::Corrupt {
                    column: "recurrence_kind",
                    reason: format!("unknown template recurrence kind {kind_raw:?}"),
                })?;
            let day = row.opt_smallint(10)?;
            let time = row.opt_text(11)?.ok_or_else(|| StoreError::Corrupt {
                column: "recurrence_time",
                reason: "missing recurrence_time on recurring template".to_owned(),
            })?;
            let tz = row.opt_text(12)?.ok_or_else(|| StoreError::Corrupt {
                column: "recurrence_tz",
                reason: "missing recurrence_tz on recurring template".to_owned(),
            })?;
            Some(TemplateRecurrence {
                kind,
                day,
                time,
                tz,
            })
        }
    };
    Ok(BoardCardTemplate {
        id: row.id(0)?,
        workspace_id: row.id(1)?,
        board_id: row.id(2)?,
        name: row.text(3)?,
        icon: row.text(4)?,
        title_pattern: row.text(5)?,
        default_properties: row.json_map(6, "default_properties")?,
        body_markdown: row.text(7)?,
        is_default: row.bool(8)?,
        recurrence,
        next_run_at: row.opt_time(13)?,
        created_by: row.opt_id(14)?.unwrap_or_default(),
        created_at: row.time(15)?,
        updated_at: row.time(16)?,
        skipped: (row.opt_time(17)?.zip(row.opt_text(18)?))
            .map(|(at, reason)| TemplateSkip { at, reason }),
    })
}

pub(super) fn recurrence_columns(
    recurrence: Option<&TemplateRecurrence>,
) -> (Option<String>, Option<i16>, Option<String>, Option<String>) {
    match recurrence {
        None => (None, None, None, None),
        Some(rec) => (
            Some(rec.kind.as_str().to_owned()),
            rec.day,
            Some(rec.time.clone()),
            Some(rec.tz.clone()),
        ),
    }
}

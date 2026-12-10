//! The card templates of a board in the trash: kept with the board's row there
//! (`deleted_containers.card_templates`), as its memberships and its places are, and made
//! again when it comes back.

use fvoci_model::board_template::BoardCardTemplate;

use super::row::{TEMPLATE_COLUMNS, recurrence_columns, template_from_row};
use crate::db::{Id, OptId, OptTime, Param, Scope, Time};
use crate::error::StoreError;
use crate::trash;

/// Keeps the card templates of a board that goes to the trash with its row there, which
/// is stored already: they go with the board's row (`ON DELETE CASCADE`).
///
/// # Errors
///
/// Returns the store's error.
pub(crate) async fn keep_with_trashed(
    scope: &mut Scope<'_>,
    board_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        TEMPLATE_COLUMNS,
        " FROM board_card_templates WHERE board_id = ",
    ]);
    sql.bind(Id(board_id)).push(" ORDER BY created_at, id");
    let templates = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(template_from_row)
        .collect::<Result<Vec<_>, _>>()?;
    let mut sql = scope.sql("UPDATE deleted_containers SET card_templates = ");
    sql.bind(Param::jsonb(&templates)?)
        .push_bind(" WHERE id = ", Id(board_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Makes the card templates the board went to the trash with again, its row back, at
/// `now`: a recurring one is next due after `now`, not at the runs it missed in the
/// trash, and one whose author's account is gone since is nobody's.
///
/// # Errors
///
/// Returns the store's error, and [`StoreError::Corrupt`] for kept templates that do
/// not read as templates.
pub(crate) async fn bring_back(
    scope: &mut Scope<'_>,
    board_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT card_templates FROM deleted_containers WHERE id = ");
    sql.bind(Id(board_id));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(());
    };
    let templates: Vec<BoardCardTemplate> = trash::from_json(&row, 0, "card_templates")?;
    for template in templates {
        let next_run_at = template
            .recurrence
            .as_ref()
            .and_then(|recurrence| recurrence.next_run_after(now));
        let (kind, day, time, tz) = recurrence_columns(template.recurrence.as_ref());
        let mut sql = scope.sql([
            "INSERT INTO board_card_templates (",
            TEMPLATE_COLUMNS,
            ") VALUES (",
        ]);
        sql.bind(Id(&template.id))
            .push_bind(", ", Id(&template.workspace_id))
            .push_bind(", ", Id(board_id))
            .push_bind(", ", &template.name)
            .push_bind(", ", &template.icon)
            .push_bind(", ", &template.title_pattern)
            .push_bind(", ", Param::jsonb(&template.default_properties)?)
            .push_bind(", ", &template.body_markdown)
            .push_bind(", ", template.is_default)
            .push_bind(", ", Param::OptText(kind))
            .push_bind(", ", Param::OptInt(day.map(i64::from)))
            .push_bind(", ", Param::OptText(time))
            .push_bind(", ", Param::OptText(tz))
            .push_bind(", ", OptTime(next_run_at))
            .push_bind(
                ", (SELECT id FROM users WHERE id = ",
                OptId(&template.created_by),
            )
            .push_bind("), ", Time(template.created_at))
            .push_bind(", ", Time(template.updated_at))
            .push(", NULL, NULL)");
        scope.execute(sql).await?;
    }
    Ok(())
}

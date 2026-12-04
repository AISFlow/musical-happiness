//! The intake forms of boards (`board_forms`): what a board's admins set, and the
//! cards whoever holds a form's address sends.
//!
//! Every write of a form holds its board first ([`containers::lock_container_of_kind`]),
//! as every write of a card does: what a form asks is checked against the board's
//! properties as they are while it is stored, and a card a form sends is stored with
//! the form's count of cards in one transaction. Which form an address opens, before
//! its organization is known, is asked in [`crate::directory`].

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BoardForm, BoardFormPatch, BoardFormSettings, CardPropertyDefinition, ContainerKind,
    FORMS_PER_BOARD, RandomAssignment, RefusalReason, Refusals,
};
use serde_json::Value;
use subtle::ConstantTimeEq as _;

use crate::Store;
use crate::blocks::insert_blocks;
use crate::card_room;
use crate::containers;
use crate::db::{Id, OptId, Param, Row, Scope, Time};
use crate::error::StoreError;
use crate::file_refs::NewBodyFiles;
use crate::notification_noting::Telling;

/// The columns of a form, in the order [`form_of_row`] reads them.
const FORM_COLUMNS: &str = "id, container_id, token, title, description, enabled, \
     submit_label, thank_you_message, title_field_label, fields, default_properties, \
     consent_required, consent_text, random_assignment, assignment_counts, \
     submission_count, created_by, created_at, updated_at";

/// A card a form sends, as [`Store::submit_board_form`] stores it.
pub struct FormCard<'a, R> {
    /// The form, by its identifier.
    pub form_id: &'a str,
    /// The board the form was found on.
    pub container_id: &'a str,
    /// The token the card came with: the form takes it only while it is the form's.
    pub token: &'a str,
    /// The card, with the values of its answers and of what the form sets unasked.
    pub card: Block,
    /// The source of randomness the form's assignment draws from.
    pub rolls: R,
}

impl<R> std::fmt::Debug for FormCard<'_, R> {
    /// Leaves out the token and the source of randomness.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FormCard")
            .field("form_id", &self.form_id)
            .field("container_id", &self.container_id)
            .field("card", &self.card.id)
            .finish_non_exhaustive()
    }
}

impl Store {
    /// The forms of a board, the oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn board_forms(&self, container_id: &str) -> Result<Vec<BoardForm>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                FORM_COLUMNS,
                " FROM board_forms WHERE container_id = ",
            ]);
            sql.bind(Id(container_id)).push(" ORDER BY created_at, id");
            let rows = scope.fetch_all(sql).await?;
            rows.iter().map(form_of_row).collect()
        })
        .await
    }

    /// A form of a board; `None` if the board has no such form.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn board_form(
        &self,
        container_id: &str,
        form_id: &str,
    ) -> Result<Option<BoardForm>, StoreError> {
        self.with_conn(async |scope| find_form(scope, container_id, form_id).await)
            .await
    }

    /// Stores a new form of a board, `form.board_id`, whose settings are checked against
    /// the board's properties as it is held.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board, or it is a template;
    /// [`StoreError::Refused`] for settings that do not fit the board
    /// ([`BoardFormSettings::check`]) or a board that has [`FORMS_PER_BOARD`] forms.
    pub async fn create_board_form(&self, form: &BoardForm) -> Result<BoardForm, StoreError> {
        self.transaction(async |scope| {
            let definitions = hold_board(scope, &form.board_id).await?;
            form.settings.check(&definitions)?;
            let mut sql = scope.sql("SELECT count(*) FROM board_forms WHERE container_id = ");
            sql.bind(Id(&form.board_id));
            let held: i64 = scope.first(sql).await?.unwrap_or_default();
            if usize::try_from(held).unwrap_or(usize::MAX) >= FORMS_PER_BOARD {
                let mut refused = Refusals::new();
                refused.refuse_at(
                    "",
                    RefusalReason::TooLong,
                    format!("a board has at most {FORMS_PER_BOARD} forms"),
                );
                return Err(refused.into());
            }
            insert_form(scope, form).await?;
            find_form(scope, &form.board_id, &form.id)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("form ID={}", form.id)))
        })
        .await
    }

    /// Changes the settings of a form of a board as `patch` says, checked against the
    /// board's properties as it is held. A form whose assignment is of another property
    /// than before, or is taken away, starts counting its draws anew.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such form, and
    /// [`StoreError::Refused`] for settings that do not fit the board.
    pub async fn update_board_form(
        &self,
        container_id: &str,
        form_id: &str,
        patch: BoardFormPatch,
    ) -> Result<BoardForm, StoreError> {
        self.transaction(async |scope| {
            let definitions = hold_board(scope, container_id).await?;
            let form = find_form(scope, container_id, form_id)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("form ID={form_id}")))?;
            let settings = form.settings.clone().patched(patch);
            settings.check(&definitions)?;
            write_settings(scope, form_id, &settings, &form.settings).await?;
            find_form(scope, container_id, form_id)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("form ID={form_id}")))
        })
        .await
    }

    /// Gives a form of a board `token` as its new token: the address the form had opens
    /// nothing from then on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such form.
    pub async fn set_board_form_token(
        &self,
        container_id: &str,
        form_id: &str,
        token: &str,
    ) -> Result<BoardForm, StoreError> {
        self.transaction(async |scope| {
            hold_board(scope, container_id).await?;
            let mut sql = scope.sql("UPDATE board_forms SET token = ");
            sql.bind(token)
                .push_bind(", updated_at = ", Time(scope.now_millis()))
                .push_bind(" WHERE id = ", Id(form_id))
                .push_bind(" AND container_id = ", Id(container_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found(format_args!("form ID={form_id}")));
            }
            find_form(scope, container_id, form_id)
                .await?
                .ok_or_else(|| StoreError::not_found(format_args!("form ID={form_id}")))
        })
        .await
    }

    /// Deletes a form of a board: its address opens nothing from then on. The cards it
    /// made stay on the board.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the board has no such form.
    pub async fn delete_board_form(
        &self,
        container_id: &str,
        form_id: &str,
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            hold_board(scope, container_id).await?;
            let mut sql = scope.sql("DELETE FROM board_forms WHERE id = ");
            sql.bind(Id(form_id))
                .push_bind(" AND container_id = ", Id(container_id));
            if scope.execute(sql).await? == 0 {
                return Err(StoreError::not_found(format_args!("form ID={form_id}")));
            }
            Ok(())
        })
        .await
    }

    /// Stores the card a form sends, made by nobody, with the option its assignment draws
    /// for it, and counts it as the form's, in one transaction; and returns it as stored
    /// with the other cards of the board the write numbered anew.
    ///
    /// The form takes the card only while it is on the board, takes cards, and still has
    /// the token the card came with: a form turned off, given a new token or deleted
    /// after the address was read takes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the form takes no card under the token, and
    /// what [`Store::insert_blocks`] returns for the card.
    pub async fn submit_board_form<R>(
        &self,
        submitted: FormCard<'_, R>,
    ) -> Result<(Block, Vec<Block>), StoreError>
    where
        R: Iterator<Item = u64> + Send,
    {
        let FormCard {
            form_id,
            container_id,
            token,
            card,
            rolls,
        } = submitted;
        let mut blocks = [card];
        let renumbered = self
            .transaction(async |scope| {
                let definitions = hold_board(scope, container_id).await?;
                let (assignment, mut counts) =
                    taking_form(scope, container_id, form_id, token).await?;
                if let Some(assignment) = &assignment
                    && let Some(option) = assignment.choose(&counts, &definitions, rolls)
                {
                    let option = option.to_owned();
                    set_value(&mut blocks[0], &assignment.property_id, &option);
                    *counts.entry(option).or_default() += 1;
                }
                let mut sql = scope.sql(
                    "UPDATE board_forms SET submission_count = submission_count + 1, \
                     assignment_counts = ",
                );
                sql.bind(Param::jsonb(&counts)?)
                    .push_bind(" WHERE id = ", Id(form_id));
                scope.execute(sql).await?;
                let telling = Telling::of(scope);
                insert_blocks(scope, &mut blocks, "", NewBodyFiles::Recorded, telling).await?;
                card_room::take_renumbered(scope, [blocks[0].id.as_str()]).await
            })
            .await?;
        let [card] = blocks;
        Ok((card, renumbered))
    }
}

/// Holds the board `container_id`, as every write of a card does, and returns its
/// properties: a form is only of a board that is no template.
async fn hold_board(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Vec<CardPropertyDefinition>, StoreError> {
    let not_found = || StoreError::not_found(format_args!("board ID={container_id}"));
    if containers::lock_container_of_kind(scope, container_id).await? != Some(ContainerKind::Board)
    {
        return Err(not_found());
    }
    let board = containers::find_container(scope, container_id)
        .await?
        .ok_or_else(not_found)?;
    if board.is_template {
        return Err(not_found());
    }
    Ok(board.card_properties)
}

/// The assignment and the counts of its draws of a form of the board that takes cards
/// under `token`; [`StoreError::NotFound`] for any other.
async fn taking_form(
    scope: &mut Scope<'_>,
    container_id: &str,
    form_id: &str,
    token: &str,
) -> Result<(Option<RandomAssignment>, BTreeMap<String, u64>), StoreError> {
    let mut sql = scope.sql(
        "SELECT token, enabled, random_assignment, assignment_counts FROM board_forms \
         WHERE id = ",
    );
    sql.bind(Id(form_id))
        .push_bind(" AND container_id = ", Id(container_id));
    let row = scope.fetch_optional(sql).await?;
    let open = row.filter(|row| {
        let held: bool = row
            .text(0)
            .is_ok_and(|held| held.as_bytes().ct_eq(token.as_bytes()).into());
        held && row.bool(1).unwrap_or(false)
    });
    let Some(row) = open else {
        return Err(StoreError::not_found(format_args!("form ID={form_id}")));
    };
    Ok((
        from_json(row.json(2, "random_assignment")?, "random_assignment")?,
        from_json(row.json(3, "assignment_counts")?, "assignment_counts")?,
    ))
}

/// Sets the value of the property `property_id` of a card block to the option `option`.
fn set_value(card: &mut Block, property_id: &str, option: &str) {
    let properties = card
        .fields
        .entry("properties")
        .or_insert_with(|| Value::Object(fvoci_model::JsonMap::new()));
    if let Value::Object(values) = properties {
        values.insert(property_id.to_owned(), Value::String(option.to_owned()));
    }
}

async fn insert_form(scope: &mut Scope<'_>, form: &BoardForm) -> Result<(), StoreError> {
    let settings = &form.settings;
    let mut sql = scope.sql(["INSERT INTO board_forms (", FORM_COLUMNS, ") VALUES ("]);
    sql.bind(Id(&form.id))
        .push_bind(", ", Id(&form.board_id))
        .push_bind(", ", form.token.as_str());
    push_settings(&mut sql, settings, ", ")?;
    sql.push_bind(", ", Param::jsonb(&form.assignment_counts)?)
        .push_bind(", ", 0_i64)
        .push_bind(", ", OptId(&form.created_by))
        .push_bind(", ", Time(form.created_at))
        .push_bind(", ", Time(form.updated_at))
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Binds the settings in the order of [`FORM_COLUMNS`], the first after `first` and
/// each other after a comma.
fn push_settings(
    sql: &mut crate::db::Sql,
    settings: &BoardFormSettings,
    first: &'static str,
) -> Result<(), StoreError> {
    let separator = ", ";
    sql.push_bind(first, settings.title.as_str())
        .push_bind(separator, settings.description.as_str())
        .push_bind(separator, settings.enabled)
        .push_bind(separator, settings.submit_label.as_str())
        .push_bind(separator, settings.thank_you_message.as_str())
        .push_bind(separator, settings.title_field_label.as_str())
        .push_bind(separator, Param::jsonb(&settings.fields)?)
        .push_bind(separator, Param::jsonb(&settings.default_properties)?)
        .push_bind(separator, settings.consent_required)
        .push_bind(separator, settings.consent_text.as_str())
        .push_bind(
            separator,
            Param::opt_jsonb(settings.random_assignment.as_ref())?,
        );
    Ok(())
}

/// Writes `settings` over those of a form, which were `before`: the counts of its draws
/// start anew where the property it draws for changes.
async fn write_settings(
    scope: &mut Scope<'_>,
    form_id: &str,
    settings: &BoardFormSettings,
    before: &BoardFormSettings,
) -> Result<(), StoreError> {
    let drawn_for = |settings: &BoardFormSettings| {
        settings
            .random_assignment
            .as_ref()
            .map(|assignment| assignment.property_id.clone())
    };
    let mut sql = scope.sql(
        "UPDATE board_forms SET (title, description, enabled, \
         submit_label, thank_you_message, title_field_label, fields, default_properties, \
         consent_required, consent_text, random_assignment) = (",
    );
    push_settings(&mut sql, settings, "")?;
    sql.push(")");
    if drawn_for(before) != drawn_for(settings) {
        sql.push(", assignment_counts = '{}'::jsonb");
    }
    sql.push_bind(", updated_at = ", Time(scope.now_millis()))
        .push_bind(" WHERE id = ", Id(form_id));
    scope.execute(sql).await?;
    Ok(())
}

async fn find_form(
    scope: &mut Scope<'_>,
    container_id: &str,
    form_id: &str,
) -> Result<Option<BoardForm>, StoreError> {
    let mut sql = scope.sql(["SELECT ", FORM_COLUMNS, " FROM board_forms WHERE id = "]);
    sql.bind(Id(form_id))
        .push_bind(" AND container_id = ", Id(container_id));
    scope
        .fetch_optional(sql)
        .await?
        .as_ref()
        .map(form_of_row)
        .transpose()
}

fn from_json<T: serde::de::DeserializeOwned + Default>(
    value: Value,
    column: &'static str,
) -> Result<T, StoreError> {
    if value.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(value).map_err(|error| StoreError::Corrupt {
        column,
        reason: error.to_string(),
    })
}

fn form_of_row(row: &Row) -> Result<BoardForm, StoreError> {
    Ok(BoardForm {
        id: row.id(0)?,
        board_id: row.id(1)?,
        token: row.text(2)?,
        settings: BoardFormSettings {
            title: row.text(3)?,
            description: row.text(4)?,
            enabled: row.bool(5)?,
            submit_label: row.text(6)?,
            thank_you_message: row.text(7)?,
            title_field_label: row.text(8)?,
            fields: from_json(row.json(9, "fields")?, "fields")?,
            default_properties: row.json_map(10, "default_properties")?,
            consent_required: row.bool(11)?,
            consent_text: row.text(12)?,
            random_assignment: from_json(row.json(13, "random_assignment")?, "random_assignment")?,
        },
        assignment_counts: from_json(row.json(14, "assignment_counts")?, "assignment_counts")?,
        submission_count: u64::try_from(row.int(15)?).unwrap_or_default(),
        created_by: row.id(16)?,
        created_at: row.time(17)?,
        updated_at: row.time(18)?,
    })
}

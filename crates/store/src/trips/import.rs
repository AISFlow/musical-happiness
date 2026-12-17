//! A trip written from a workbook (`.xlsx`): made new, or written over in one
//! transaction; and the trip tables written back from the trash and copied.

use std::collections::BTreeMap;

use fvoci_model::{
    Block, BlockPatch, BodyChange, Container, ContainerKind, ContainerMember, ContainerRole,
    ContainerVisibility, PAGE_ORDER_FIELD, TripExpense, TripExpenseSplit, TripImportCounts,
    TripNoteSeed, TripSettings, TripSettingsUpdate, TripTraveler, new_id, note_field_map,
    note_fields, spread_orders,
};
use serde_json::Value;

use super::TripRawData;
use super::expenses::insert_expense_with_splits;
use super::guards::{Attach, put_record_files};
use super::notes::{insert_notes, insert_notes_at, is_note};
use crate::Store;
use crate::blocks::{self, patch_block};
use crate::body_versions::BodyWrite;
use crate::container_membership::{Standing, standing_holds};
use crate::containers;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::notification_noting::Telling;
use crate::trash;

/// A trip as a workbook gives it, ready to be written in one transaction.
#[derive(Debug, Clone)]
pub struct TripImportBundle {
    /// Trip container title.
    pub title: String,
    /// Dates, currencies, rates and budget of a new trip.
    pub settings: TripSettings,
    /// What the workbook says of the dates, currencies, rates and budget, written over
    /// a trip's own as they are under its lock ([`Store::replace_trip_from_bundle`]):
    /// what it leaves out stays as the trip has it, and so do its privacy toggles and
    /// `allowExternalGeo`.
    pub settings_update: TripSettingsUpdate,
    /// Travelers, whose identifiers the expenses' payers and splits name; each gets a
    /// new one.
    pub travelers: Vec<TripTraveler>,
    /// The notes, in their order: the overview, the days and the Plan B.
    pub notes: Vec<TripNoteSeed>,
    /// The expenses, with their splits.
    pub expenses: Vec<TripExpense>,
}

impl TripImportBundle {
    /// What the bundle writes.
    #[must_use]
    pub fn counts(&self) -> TripImportCounts {
        TripImportCounts {
            travelers: self.travelers.len(),
            notes: self.notes.len(),
            lines: 0,
            expenses: self.expenses.len(),
        }
    }
}

/// Inserts `settings` verbatim for `container_id` inside an active transaction.
async fn write_settings(
    scope: &mut Scope<'_>,
    container_id: &str,
    settings: &TripSettings,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO trip_settings (org_id, container_id, start_date, end_date, \
         home_currency, default_trip_currency, exchange_rates_json, budget_home_minor, \
         allow_external_geo, share_hide_expenses, share_hide_sensitive_notes, updated_at) \
         VALUES (",
    );
    sql.bind(scope.org()?)
        .push_bind(", ", Id(container_id))
        .push_bind(", ", Param::OptText(settings.start_date.clone()))
        .push_bind(", ", Param::OptText(settings.end_date.clone()))
        .push_bind(", ", &settings.home_currency)
        .push_bind(", ", &settings.default_trip_currency)
        .push_bind(", ", Param::jsonb(&settings.exchange_rates)?)
        .push_bind(", ", Param::OptInt(settings.budget_home_minor))
        .push_bind(", ", settings.allow_external_geo)
        .push_bind(", ", settings.share_hide_expenses)
        .push_bind(", ", settings.share_hide_sensitive_notes)
        .push_bind(
            ", ",
            Time(if settings.updated_at > 0 {
                settings.updated_at
            } else {
                now
            }),
        )
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

async fn write_traveler(
    scope: &mut Scope<'_>,
    container_id: &str,
    t: &TripTraveler,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO trip_travelers (org_id, id, container_id, sort_order, name, user_id, \
         role, active_from, active_until, created_at, updated_at) VALUES (",
    );
    sql.bind(scope.org()?)
        .push_bind(", ", Id(&t.id))
        .push_bind(", ", Id(container_id))
        .push_bind(", ", i64::from(t.sort_order))
        .push_bind(", ", &t.name)
        .push_bind(", ", OptId(t.user_id.as_deref().unwrap_or("")))
        .push_bind(", ", &t.role)
        .push_bind(", ", Param::OptText(t.active_from.clone()))
        .push_bind(", ", Param::OptText(t.active_until.clone()))
        .push_bind(
            ", ",
            Time(if t.created_at > 0 { t.created_at } else { now }),
        )
        .push_bind(
            ", ",
            Time(if t.updated_at > 0 { t.updated_at } else { now }),
        )
        .push(")");
    scope.execute(sql).await?;
    Ok(())
}

/// Restores the trip tables from `data` keeping their identifiers (for a trip back from
/// the trash), with the files its expenses attach.
pub(super) async fn write_raw_data(
    scope: &mut Scope<'_>,
    container_id: &str,
    data: &TripRawData,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    write_settings(scope, container_id, &data.settings, now).await?;
    for t in &data.travelers {
        write_traveler(scope, container_id, t, now).await?;
    }
    for e in &data.expenses {
        let mut row = e.clone();
        row.container_id = container_id.to_owned();
        insert_expense_with_splits(scope, &row).await?;
        attach_restored(scope, container_id, &row.id, &row.file_ids).await?;
    }
    Ok(())
}

/// Puts down the files a restored record attaches; a record with none has none to put.
async fn attach_restored(
    scope: &mut Scope<'_>,
    container_id: &str,
    record_id: &str,
    file_ids: &[String],
) -> Result<(), StoreError> {
    if file_ids.is_empty() {
        return Ok(());
    }
    put_record_files(scope, container_id, record_id, file_ids, Attach::Restored).await
}

/// Copies `raw` into a new container `target_id`, regenerating every primary key and
/// remapping all traveler references cleanly. The copy attaches no files: those of the
/// source are the source's, and a copy of a trip has no file records of its own.
pub(super) async fn clone_raw_data(
    scope: &mut Scope<'_>,
    target_id: &str,
    raw: &TripRawData,
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let cloned = rebuild_with_fresh_ids(target_id, raw, now);
    write_raw_data(scope, target_id, &cloned).await
}

fn rebuild_with_fresh_ids(target_id: &str, raw: &TripRawData, now: i64) -> TripRawData {
    let mut traveler_map: BTreeMap<&str, String> = BTreeMap::new();
    let travelers = raw
        .travelers
        .iter()
        .map(|t| {
            let mapped = new_id();
            traveler_map.insert(t.id.as_str(), mapped.clone());
            TripTraveler {
                id: mapped,
                container_id: target_id.to_owned(),
                user_id: None,
                created_at: now,
                updated_at: now,
                ..t.clone()
            }
        })
        .collect();
    let expenses = raw
        .expenses
        .iter()
        .map(|e| TripExpense {
            id: new_id(),
            container_id: target_id.to_owned(),
            file_ids: Vec::new(),
            paid_by_traveler_id: e
                .paid_by_traveler_id
                .as_deref()
                .and_then(|old| traveler_map.get(old))
                .cloned(),
            splits: e
                .splits
                .iter()
                .filter_map(|sp| {
                    traveler_map
                        .get(sp.traveler_id.as_str())
                        .map(|tid| TripExpenseSplit {
                            traveler_id: tid.clone(),
                            share_minor: sp.share_minor,
                            weight: sp.weight,
                        })
                })
                .collect(),
            created_at: now,
            updated_at: now,
            ..e.clone()
        })
        .collect();
    TripRawData {
        settings: TripSettings {
            container_id: target_id.to_owned(),
            updated_at: now,
            ..raw.settings.clone()
        },
        travelers,
        expenses,
    }
}

impl Store {
    /// Makes a trip of `bundle` in `workspace_id`, `creator_id` its admin, in one
    /// transaction: its settings, travelers, expenses and notes. Returns it with its
    /// notes as stored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] or [`StoreError::InvalidContainer`] if creation fails.
    pub async fn import_trip_bundle(
        &self,
        workspace_id: &str,
        creator_id: &str,
        bundle: &TripImportBundle,
    ) -> Result<(Container, Vec<Block>), StoreError> {
        self.transaction(async |scope| {
            let now = scope.now_millis();
            let container_id = new_id();
            let container = Container {
                id: container_id.clone(),
                workspace_id: workspace_id.to_owned(),
                kind: ContainerKind::Trip,
                visibility: ContainerVisibility::Private,
                created_by: creator_id.to_owned(),
                modified_by: creator_id.to_owned(),
                title: bundle.title.clone(),
                created_at: now,
                updated_at: now,
                ..Container::default()
            };
            container.check_storable()?;
            containers::insert_container_row(scope, &container).await?;
            let admin = ContainerMember::new(&container_id, creator_id, ContainerRole::Admin);
            containers::save_member(scope, &admin).await?;
            clone_raw_data(scope, &container_id, &raw_of(bundle)).await?;
            let notes = insert_notes(scope, &container_id, &bundle.notes, creator_id).await?;
            Ok((container, notes))
        })
        .await
    }

    /// Writes `bundle` over the trip `trip_id` in one transaction under its lock, for
    /// the editor `asked` says, as their permission was checked: an untitled trip adopts
    /// `bundle.title` (when non-empty and within [`fvoci_model::TRIP_MAX_TITLE_CHARS`])
    /// while a named trip keeps its title; its settings as `bundle.settings_update` says
    /// over the trip's own; its travelers and expenses anew; and its notes, each note of
    /// the workbook over the trip's note of the same section and day (or, of the days
    /// without one, the same place among them), whose body is written whole by them with
    /// its versions kept, the rest of the workbook's added after, and the trip's notes
    /// the workbook has none for moved to the trash. The caller writes around the
    /// documents of the notes `held`, which must be every note the trip has. Returns the
    /// trip container as stored, the notes written or added, and the notes moved to the
    /// trash.
    ///
    /// The writer is read again with the organization and the trip held, as
    /// [`Store::add_member_asked`] reads who asks: one demoted or removed since the
    /// check (while the workbook was read) writes nothing, and the trip is not there for
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `trip_id` is not a `Trip` or the writer is
    /// no longer what `asked` says, [`StoreError::Refused`] for settings the trip's
    /// would not take ([`TripSettingsUpdate::check_budget_currency`], dates out of
    /// order), and [`StoreError::Stale`] for a note of the trip that is not in `held`
    /// (added since the caller read the trip): nothing is written.
    pub async fn replace_trip_from_bundle(
        &self,
        trip_id: &str,
        bundle: &TripImportBundle,
        held: &[String],
        asked: Standing<'_>,
    ) -> Result<(Container, Vec<Block>, Vec<Block>), StoreError> {
        bundle.settings_update.validate()?;
        self.transaction(async |scope| {
            standing_holds(scope, trip_id, asked).await?;
            super::lock_trip_container(scope, trip_id).await?;
            let mut container = containers::get_container(scope, trip_id).await?;
            if container.title.trim().is_empty() {
                let next_title = bundle.title.trim();
                if !next_title.is_empty()
                    && next_title.chars().count() <= fvoci_model::TRIP_MAX_TITLE_CHARS
                {
                    next_title.clone_into(&mut container.title);
                    containers::insert_container(scope, &mut container, asked.user_id).await?;
                }
            }
            let current = super::read_settings(scope, trip_id).await?;
            let settings = super::merge_settings_update(current, &bundle.settings_update)?;
            clear_rows(scope, trip_id).await?;
            let raw = TripRawData {
                settings,
                ..raw_of(bundle)
            };
            clone_raw_data(scope, trip_id, &raw).await?;
            let (written, trashed) =
                write_notes_over(scope, trip_id, &bundle.notes, held, asked.user_id).await?;
            Ok((container, written, trashed))
        })
        .await
    }
}

/// The trip tables of `bundle`.
fn raw_of(bundle: &TripImportBundle) -> TripRawData {
    TripRawData {
        settings: bundle.settings.clone(),
        travelers: bundle.travelers.clone(),
        expenses: bundle.expenses.clone(),
    }
}

/// Deletes the settings, travelers and expenses of a trip held, and forgets the files
/// its expenses attached.
async fn clear_rows(scope: &mut Scope<'_>, trip_id: &str) -> Result<(), StoreError> {
    let mut sql = scope.sql("SELECT id FROM trip_expenses WHERE container_id = ");
    sql.bind(Id(trip_id));
    let expense_ids: Vec<String> = scope.all(sql).await?;
    for expense_id in &expense_ids {
        put_record_files(scope, trip_id, expense_id, &[], Attach::Checked).await?;
    }
    for table in [
        "trip_expense_splits",
        "trip_expenses",
        "trip_travelers",
        "trip_settings",
    ] {
        let mut sql = scope.sql(["DELETE FROM ", table, " WHERE container_id = "]);
        sql.bind(Id(trip_id));
        scope.execute(sql).await?;
    }
    Ok(())
}

/// Writes `seeds` over the notes of a trip held ([`Store::replace_trip_from_bundle`]).
async fn write_notes_over(
    scope: &mut Scope<'_>,
    trip_id: &str,
    seeds: &[TripNoteSeed],
    held: &[String],
    user_id: &str,
) -> Result<(Vec<Block>, Vec<Block>), StoreError> {
    let mut sql = blocks::select_blocks(scope);
    sql.push_bind(" WHERE container_id = ", Id(trip_id))
        .push(" AND type = 'page' AND parent_id IS NULL");
    let mut existing: Vec<Block> = blocks::fetch_blocks(scope, sql)
        .await?
        .into_iter()
        .filter(is_note)
        .collect();
    // A note written or trashed outside its room would leave its editors on a body it
    // no longer has.
    if let Some(note) = existing.iter().find(|note| !held.contains(&note.id)) {
        return Err(StoreError::Stale {
            id: note.id.clone(),
            read_at: 0,
            updated_at: note.updated_at,
        });
    }
    existing.sort_by(|a, b| order_of(a).cmp(&order_of(b)).then_with(|| a.id.cmp(&b.id)));
    let pairs = pair_notes(&existing, seeds);
    // Every note takes the workbook's place: a note added between two goes there.
    let orders = spread_orders(seeds.len());
    let mut written = Vec::new();
    let mut added = Vec::new();
    for ((seed, found), order) in seeds.iter().zip(&pairs).zip(orders) {
        let Some(index) = found else {
            added.push((seed, order));
            continue;
        };
        let mut updated_fields = note_field_map(seed.section_kind, seed.day_date.as_deref());
        updated_fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::from(order));
        let patch = BlockPatch {
            title: Some(seed.title.clone()),
            updated_fields,
            deleted_fields: if seed.day_date.is_none() {
                vec![fvoci_model::TRIP_DAY_DATE_FIELD.to_owned()]
            } else {
                Vec::new()
            },
            body: seed.body.clone().map_or(BodyChange::Clear, BodyChange::Set),
            ..BlockPatch::default()
        };
        let id = existing[*index].id.clone();
        let telling = Telling::Written;
        written.push(patch_block(scope, &id, &patch, user_id, BodyWrite::Whole, telling).await?);
    }
    let mut trashed = Vec::new();
    for (index, note) in existing.iter().enumerate() {
        if !pairs.contains(&Some(index)) {
            trashed.extend(trash::delete_block(scope, &note.id, user_id).await?);
        }
    }
    written.extend(insert_notes_at(scope, trip_id, &added, user_id).await?);
    Ok((written, trashed))
}

fn order_of(block: &Block) -> String {
    block
        .fields
        .get(fvoci_model::PAGE_ORDER_FIELD)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// For each of `seeds`, the index of the note of `existing` it is written over: the
/// first not yet taken of the same section and day, or for a day without a date, the
/// first day without one not yet taken.
fn pair_notes(existing: &[Block], seeds: &[TripNoteSeed]) -> Vec<Option<usize>> {
    let mut taken = vec![false; existing.len()];
    seeds
        .iter()
        .map(|seed| {
            let found = existing.iter().enumerate().position(|(index, note)| {
                let (section, day) = note_fields(&note.fields);
                !taken[index] && section == seed.section_kind && day == seed.day_date
            });
            if let Some(index) = found {
                taken[index] = true;
            }
            found
        })
        .collect()
}

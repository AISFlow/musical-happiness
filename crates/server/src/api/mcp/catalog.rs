//! MCP tools for the taste and place catalogs: the collections of a workspace and their
//! entries, and an entry recorded or changed.
//!
//! An entry goes here by the words people use of it: its rating in stars, half by half,
//! its `memo` (the entry's `notes`), the day it was visited (`experiencedOn`). What kind
//! of thing it is (`category`) is its collection's to say. A place is read offline from
//! a map link or coordinates: nothing is sent to a map service.

use fvoci_model::catalog::{
    Catalog, CatalogCategory, CatalogEntry, CatalogEntryCursor, CatalogEntryFilter,
    CatalogEntryPage, CreateCatalogEntry, PatchCatalogEntry, parse_min_rating, search_words,
};
use fvoci_model::{ApiTokenScope, ContainerKinds, Refusals, is_id};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::reads::to_json;
use super::text_budget::TextBudget;
use super::tools::{McpPayload, ToolError, enter};
use crate::api::workspace::InWorkspace;
use crate::app::{App, Caller};
use crate::auth::now_millis;
use crate::error::AppError;

/// How many entries a page of `list_catalog_entries` holds unless told, and at most.
const ENTRIES_GIVEN: u32 = 30;
const ENTRIES_GIVEN_MAX: u32 = 100;

/// What a collection, and an entry, that is not there is called.
const COLLECTION: &str = "catalog";
const ENTRY: &str = "catalog entry";

/// Arguments for `list_catalog_entries`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ListCatalogEntriesArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// Only the entries of this collection (`collections` of the answer).
    #[serde(default)]
    collection_id: Option<String>,
    /// Only the collections of this category, and their entries.
    #[serde(default)]
    #[schema(inline)]
    category: Option<CatalogCategory>,
    /// Only the entries of at least this many stars, 0.5 to 5 in halves.
    #[serde(default)]
    #[schema(minimum = 0.5, maximum = 5.0, multiple_of = 0.5)]
    min_rating: Option<f64>,
    /// Only the entries that hold every word of it.
    #[serde(default)]
    query: Option<String>,
    /// `nextCursor` of the page before.
    #[serde(default)]
    cursor: Option<String>,
    /// How many entries a page holds (1 to 100; 30 if left out).
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100)]
    limit: Option<u32>,
}

/// Arguments for `save_catalog_entry`.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SaveCatalogEntryArguments {
    /// The workspace, as `list_workspaces` names it.
    workspace_id: String,
    /// The collection it is in (`list_catalog_entries`).
    collection_id: String,
    /// The entry to change (`list_catalog_entries`); a new one if left out.
    #[serde(default)]
    entry_id: Option<String>,
    /// What it is called. Needed for a new one.
    #[serde(default)]
    #[schema(max_length = 200)]
    title: Option<String>,
    /// The category the collection is meant to be of: refused, writing nothing, where
    /// it is of another. An entry has none of its own.
    #[serde(default)]
    #[schema(inline)]
    category: Option<CatalogCategory>,
    /// Its rating in stars, 0.5 to 5 in halves.
    #[serde(default)]
    #[schema(minimum = 0.5, maximum = 5.0, multiple_of = 0.5)]
    rating: Option<f64>,
    /// A line of it (at most 300 characters).
    #[serde(default)]
    #[schema(max_length = 300)]
    one_liner: Option<String>,
    /// What there is to say of it (at most 10,000 characters), written whole: never one
    /// that was read cut (`memoTruncated`).
    #[serde(default)]
    #[schema(max_length = 10_000)]
    memo: Option<String>,
    /// The day it was visited, read or seen (`YYYY-MM-DD`).
    #[serde(default)]
    visited_date: Option<String>,
    /// Where it is: a Google or Apple Maps link, or coordinates (`37.52, 127.04`); an
    /// address alone is refused. Empty takes the place away.
    #[serde(default)]
    #[schema(max_length = 2048)]
    location_text: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedCatalog {
    collections: Vec<Collection>,
    entries: Vec<ReadEntry>,
    next_cursor: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Collection {
    id: String,
    title: String,
    icon: String,
    category: CatalogCategory,
    description: String,
    entry_count: u64,
}

impl From<Catalog> for Collection {
    fn from(catalog: Catalog) -> Self {
        Self {
            id: catalog.id,
            title: catalog.title,
            icon: catalog.icon,
            category: catalog.category,
            description: catalog.description,
            entry_count: catalog.entry_count,
        }
    }
}

/// An entry as both tools answer with it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadEntry {
    id: String,
    collection_id: String,
    title: String,
    subtitle: String,
    rating: Option<f64>,
    one_liner: String,
    memo: String,
    memo_truncated: bool,
    visited_date: String,
    tags: Vec<String>,
    location: Option<Location>,
    updated_at: i64,
}

/// Where an entry is, as much of it as is known.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    place_name: String,
    region: String,
    formatted_address: String,
    country_code: Option<String>,
    lat: Option<f64>,
    lng: Option<f64>,
    maps_url: String,
}

/// `entry` as an agent reads it, its memo cut to what is left of `budget`.
fn read_entry(entry: CatalogEntry, budget: &mut TextBudget) -> ReadEntry {
    let mut memo = entry.notes;
    let memo_truncated = budget.cut(&mut memo);
    let placed = entry.lat.is_some()
        || [
            &entry.place_name,
            &entry.region,
            &entry.formatted_address,
            &entry.maps_url,
        ]
        .into_iter()
        .any(|text| !text.is_empty());
    ReadEntry {
        id: entry.id,
        collection_id: entry.catalog_id,
        title: entry.title,
        subtitle: entry.subtitle,
        rating: entry.rating_half.map(|halves| f64::from(halves) / 2.0),
        one_liner: entry.one_liner,
        memo,
        memo_truncated,
        visited_date: entry.experienced_on,
        tags: entry.tags,
        location: placed.then_some(Location {
            place_name: entry.place_name,
            region: entry.region,
            formatted_address: entry.formatted_address,
            country_code: entry.country_code,
            lat: entry.lat,
            lng: entry.lng,
            maps_url: entry.maps_url,
        }),
        updated_at: entry.updated_at,
    }
}

/// `stars` in half stars, as an entry keeps them.
fn half_stars(stars: f64, member: &str) -> Result<u8, ToolError> {
    parse_min_rating(&stars.to_string()).ok_or_else(|| {
        ToolError::Arguments(format!("{member} is 0.5 to 5 stars in halves, not {stars}"))
    })
}

/// The workspace `workspace_id` for a member who works in it.
async fn enter_worker(
    app: &App,
    caller: &Caller,
    workspace_id: &str,
    needs: ApiTokenScope,
) -> Result<InWorkspace, AppError> {
    enter(app, caller, workspace_id, needs, ContainerKinds::BOARDS)
        .await?
        .require_no_guest()
}

/// The collections of the workspace, which `collection_id` names one of if given.
async fn collections_of(
    ws: &InWorkspace,
    collection_id: Option<&str>,
) -> Result<Vec<Catalog>, AppError> {
    let collections = ws.app.list_catalogs(&ws.workspace_id).await?;
    if collection_id.is_some_and(|id| !collections.iter().any(|catalog| catalog.id == id)) {
        return Err(AppError::not_found(COLLECTION));
    }
    Ok(collections)
}

/// Lists the collections of the workspace and a page of their entries, the latest first.
pub(super) async fn list_catalog_entries(
    app: &App,
    caller: &Caller,
    arguments: ListCatalogEntriesArguments,
) -> Result<McpPayload, ToolError> {
    let min_rating_half = arguments
        .min_rating
        .map(|stars| half_stars(stars, "minRating"))
        .transpose()?;
    let after = arguments
        .cursor
        .as_deref()
        .map(|text| {
            text.parse::<CatalogEntryCursor>()
                .map_err(|_| ToolError::arguments("cursor is not one this list answered"))
        })
        .transpose()?;
    let limit = arguments.limit.unwrap_or(ENTRIES_GIVEN);
    if !(1..=ENTRIES_GIVEN_MAX).contains(&limit) {
        return Err(ToolError::arguments("limit must be between 1 and 100"));
    }
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Read).await?;
    let mut collections = collections_of(&ws, arguments.collection_id.as_deref()).await?;
    if let Some(category) = arguments.category {
        collections.retain(|catalog| catalog.category == category);
    }
    let filter = CatalogEntryFilter {
        catalog_id: arguments.collection_id,
        min_rating_half,
        tag: None,
        year: None,
        has_location: None,
        words: search_words(arguments.query.as_deref().unwrap_or_default()),
        after,
        limit,
    };
    let page = match (&filter.catalog_id, arguments.category) {
        // A collection of another category has no entry of the one asked for.
        (Some(asked), _) if !collections.iter().any(|catalog| catalog.id == *asked) => {
            CatalogEntryPage {
                entries: Vec::new(),
                next_cursor: None,
            }
        }
        (None, Some(_)) => entries_of_all(&ws, &collections, filter).await?,
        _ => ws.app.catalog_entries(&ws.workspace_id, &filter).await?,
    };
    let mut budget = TextBudget::new();
    Ok(to_json(&ListedCatalog {
        collections: collections.into_iter().map(Collection::from).collect(),
        entries: page
            .entries
            .into_iter()
            .map(|entry| read_entry(entry, &mut budget))
            .collect(),
        next_cursor: page.next_cursor,
    })?)
}

/// The page `filter` asks for of the entries of all of `collections`. A cursor is the
/// place of an entry in the order of every list of them, so the page is the first of
/// what each collection has after it.
async fn entries_of_all(
    ws: &InWorkspace,
    collections: &[Catalog],
    mut filter: CatalogEntryFilter,
) -> Result<CatalogEntryPage, AppError> {
    let limit = usize::try_from(filter.limit).unwrap_or(usize::MAX);
    let mut entries: Vec<CatalogEntry> = Vec::new();
    let mut more = false;
    for catalog in collections {
        filter.catalog_id = Some(catalog.id.clone());
        let page = ws.app.catalog_entries(&ws.workspace_id, &filter).await?;
        entries.extend(page.entries);
        entries.sort_by(|a, b| {
            (&b.experienced_on, b.created_at, &b.id).cmp(&(&a.experienced_on, a.created_at, &a.id))
        });
        more |= page.next_cursor.is_some() || entries.len() > limit;
        entries.truncate(limit);
    }
    let next_cursor = entries
        .last()
        .filter(|_| more)
        .map(|last| CatalogEntryCursor::after(last).to_string());
    Ok(CatalogEntryPage {
        entries,
        next_cursor,
    })
}

/// Records an entry of a collection, or changes one.
pub(super) async fn save_catalog_entry(
    app: &App,
    caller: &Caller,
    arguments: SaveCatalogEntryArguments,
) -> Result<McpPayload, ToolError> {
    let rating_half = arguments
        .rating
        .map(|stars| half_stars(stars, "rating"))
        .transpose()?;
    let ws = enter_worker(app, caller, &arguments.workspace_id, ApiTokenScope::Write).await?;
    let collection_id = arguments.collection_id.as_str();
    let collections = collections_of(&ws, Some(collection_id)).await?;
    let other_category = collections.iter().any(|catalog| {
        catalog.id == collection_id
            && arguments
                .category
                .is_some_and(|category| category != catalog.category)
    });
    if other_category {
        return Err(AppError::bad_request(
            "the collection is of another category: an entry is of its collection's",
        )
        .with_field("category")
        .into());
    }
    let (workspace_id, user_id) = (&ws.workspace_id, &ws.caller.user_id);
    let entry = match arguments.entry_id.as_deref() {
        None => {
            let new = CreateCatalogEntry {
                title: arguments.title.unwrap_or_default(),
                rating_half,
                one_liner: arguments.one_liner.unwrap_or_default(),
                notes: arguments.memo.unwrap_or_default(),
                experienced_on: arguments.visited_date.unwrap_or_default(),
                location_text: arguments.location_text.unwrap_or_default(),
                ..CreateCatalogEntry::default()
            };
            let draft = new.check().map_err(at_arguments)?;
            ws.app
                .create_catalog_entry(workspace_id, collection_id, user_id, &draft, now_millis())
                .await?
        }
        Some(entry_id) => {
            if !is_id(entry_id) {
                return Err(AppError::not_found(ENTRY).into());
            }
            let patch = PatchCatalogEntry {
                title: arguments.title,
                rating_half: rating_half.map(Some),
                one_liner: arguments.one_liner,
                notes: arguments.memo,
                experienced_on: arguments.visited_date,
                location_text: arguments.location_text,
                ..PatchCatalogEntry::default()
            };
            if patch == PatchCatalogEntry::default() {
                return Err(ToolError::arguments("there is nothing to change"));
            }
            let change = patch.check().map_err(at_arguments)?;
            let now = now_millis();
            ws.app
                .update_catalog_entry(workspace_id, collection_id, entry_id, user_id, &change, now)
                .await?
        }
    };
    Ok(to_json(&read_entry(entry, &mut TextBudget::new()))?)
}

/// What an entry's own checks refused, at the arguments that go by another name.
fn at_arguments(refused: Refusals) -> AppError {
    AppError::from(refused)
        .moved("/notes", "/memo")
        .moved("/experiencedOn", "/visitedDate")
}

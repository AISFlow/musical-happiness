//! Workspace search (`Cmd+K`) across readable trips: their titles, their notes and their
//! expenses. A trip's notes are searched here and not in the search index, which holds
//! no trip's (`search_docs`): what a trip holds is read only by who reads the trip.

use fvoci_model::search::HitKind;
use fvoci_model::{ContainerKind, SearchHit, SearchTripDay, SnippetPart};

use std::time::Instant;

use super::notes::days::{day_notes_sql, places_of};
use crate::Store;
use crate::db::{Id, Scope, Sql};
use crate::error::StoreError;

/// Maximum number of trip hits returned per search request.
const MAX_TRIP_SEARCH_LIMIT: usize = 100;

/// Adds a case-insensitive substring check using `strpos`, never `LIKE`, avoiding
/// wildcard interpretation and quadratic pattern backtracking. ASCII letters alone are
/// put in lower case, as `lower` does under the collation `C`.
fn push_contains(sql: &mut Sql, column: &'static str, word: &str) {
    let needle = word.to_ascii_lowercase();
    sql.push_bind(["strpos(lower(", column, " COLLATE \"C\"), "], needle)
        .push(") > 0");
}

/// Builds snippet parts highlighting the first occurrence of any query word.
fn build_snippet(text: &str, words: &[String]) -> Vec<SnippetPart> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for w in words {
        let wl = w.to_ascii_lowercase();
        if wl.is_empty() {
            continue;
        }
        if let Some(pos) = lower.find(&wl) {
            let candidate = (pos, pos + wl.len());
            if best.is_none_or(|b| candidate.0 < b.0) {
                best = Some(candidate);
            }
        }
    }
    let Some((start, end)) = best else {
        return vec![SnippetPart {
            text: fvoci_model::ellipsized(trimmed, 160),
            matched: false,
        }];
    };
    let mut parts = Vec::new();
    if start > 0 && trimmed.is_char_boundary(start) {
        parts.push(SnippetPart {
            text: trimmed[..start].to_owned(),
            matched: false,
        });
    }
    if trimmed.is_char_boundary(start) && trimmed.is_char_boundary(end) {
        parts.push(SnippetPart {
            text: trimmed[start..end].to_owned(),
            matched: true,
        });
    }
    if end < trimmed.len() && trimmed.is_char_boundary(end) {
        parts.push(SnippetPart {
            text: fvoci_model::ellipsized(&trimmed[end..], 120),
            matched: false,
        });
    }
    parts
}

impl Store {
    /// Searches readable `Trip` containers in `workspace_id` matching every word in `words`
    /// across:
    /// - Trip container title
    /// - Note `title` and body text
    /// - Expense `title` and `notes`
    ///
    /// Caller MUST pass only `readable_trip_ids` that the authenticated user is permitted to read.
    /// Its statements read one snapshot, so a day's date and its place among the trip's days
    /// are of one moment, as a trip's read has them. Each statement is stopped at `by`: `None`
    /// if one was.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if any query fails otherwise.
    pub async fn search_trip_content(
        &self,
        workspace_id: &str,
        readable_trip_ids: &[String],
        words: &[String],
        limit: usize,
        by: Instant,
    ) -> Result<Option<Vec<SearchHit>>, StoreError> {
        let words: Vec<String> = words
            .iter()
            .filter(|w| !w.is_empty() && !w.contains('\0'))
            .cloned()
            .collect();
        if readable_trip_ids.is_empty() || words.is_empty() || limit == 0 {
            return Ok(Some(Vec::new()));
        }
        let capped = limit.min(MAX_TRIP_SEARCH_LIMIT);
        let capped_i64 = i64::try_from(capped).unwrap_or(100);

        self.read_snapshot(async |snapshot| {
            let scope = snapshot.scope();
            let mut hits = Vec::new();
            let trips = (workspace_id, readable_trip_ids);
            if !search_trip_titles(scope, trips, &words, (capped_i64, by), &mut hits).await? {
                return Ok(None);
            }
            for rows in [&NOTES, &EXPENSES] {
                if hits.len() < capped {
                    let asked = (capped_i64, by);
                    if !search_trip_rows(scope, rows, trips, &words, asked, &mut hits).await? {
                        return Ok(None);
                    }
                }
            }
            hits.truncate(capped);
            Ok(Some(hits))
        })
        .await
    }
}

/// Adds the trips whose titles have every word of `words` to `hits`, at most `limit`, by
/// `by`: whether the statement ended by then.
async fn search_trip_titles(
    scope: &mut Scope<'_>,
    (workspace_id, trip_ids): (&str, &[String]),
    words: &[String],
    (limit, by): (i64, Instant),
    hits: &mut Vec<SearchHit>,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(
        "SELECT c.id, c.title FROM containers AS c \
         WHERE c.workspace_id = ",
    );
    sql.bind(Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Trip.as_str())
        .push_bind(" AND c.is_template = ", false)
        .push(" AND c.id IN (")
        .bind_list(trip_ids.iter().map(|id| Id(id)))
        .push(")");
    for word in words {
        sql.push(" AND ");
        push_contains(&mut sql, "c.title", word);
    }
    sql.push(" ORDER BY c.updated_at DESC, c.id ASC")
        .push_bind(" LIMIT ", limit);
    let Some(rows) = scope.fetch_all_by(sql, by).await? else {
        return Ok(false);
    };
    for row in rows {
        let id = row.id(0)?;
        let title = row.text(1)?;
        hits.push(SearchHit {
            id: id.clone(),
            kind: HitKind::Trip,
            container_id: Some(id),
            container_kind: Some(ContainerKind::Trip),
            container_title: title.clone(),
            title: title.clone(),
            number: None,
            card_key: None,
            page: None,
            file: None,
            paper: None,
            trip_day: None,
            snippet: build_snippet(&title, words),
        });
    }
    Ok(true)
}

/// One table of trip content [`search_trip_rows`] reads: what it selects as
/// `(id, container_id, trip title, title, text, section, day, trip's first day)`, from
/// where, and what of it the words are looked for in.
struct Rows {
    select: &'static str,
    alias: &'static str,
    filter: &'static str,
    columns: [&'static str; 2],
}

/// The notes of trips: their titles and their bodies' text.
const NOTES: Rows = Rows {
    select: "SELECT r.id, r.container_id, c.title, r.title, COALESCE(r.body_text, ''), \
             r.fields ->> 'tripSectionKind', r.fields ->> 'dayDate', \
             (SELECT s.start_date FROM trip_settings AS s \
              WHERE s.container_id = r.container_id AND s.org_id = r.org_id) \
             FROM blocks AS r JOIN containers AS c ON c.id = r.container_id",
    alias: "r",
    filter: " AND r.type = 'page' AND r.parent_id IS NULL",
    columns: ["r.title", "COALESCE(r.body_text, '')"],
};

/// The expenses of trips: their titles and notes.
const EXPENSES: Rows = Rows {
    select: "SELECT r.id, r.container_id, c.title, r.title, r.notes, \
             NULL::text, NULL::text, NULL::text \
             FROM trip_expenses AS r JOIN containers AS c ON c.id = r.container_id",
    alias: "r",
    filter: "",
    columns: ["r.title", "r.notes"],
};

/// Adds the rows of `rows` that have every word of `words` to `hits`, at most `limit`,
/// by `by`: whether the statement ended by then.
async fn search_trip_rows(
    scope: &mut Scope<'_>,
    rows: &Rows,
    (workspace_id, trip_ids): (&str, &[String]),
    words: &[String],
    (limit, by): (i64, Instant),
    hits: &mut Vec<SearchHit>,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql(rows.select);
    sql.push(&scope.same_organization(&[(rows.alias, "c")]))
        .push_bind(" WHERE c.workspace_id = ", Id(workspace_id))
        .push_bind(" AND c.kind = ", ContainerKind::Trip.as_str())
        .push_bind(" AND c.is_template = ", false)
        .push_bind(" AND r.org_id = ", scope.org()?)
        .push(rows.filter)
        .push(" AND r.container_id IN (")
        .bind_list(trip_ids.iter().map(|id| Id(id)))
        .push(")");
    for word in words {
        sql.push(" AND (");
        push_contains(&mut sql, rows.columns[0], word);
        sql.push(" OR ");
        push_contains(&mut sql, rows.columns[1], word);
        sql.push(")");
    }
    sql.push(" ORDER BY r.updated_at DESC, r.id ASC")
        .push_bind(" LIMIT ", limit);
    let Some(found) = scope.fetch_all_by(sql, by).await? else {
        return Ok(false);
    };
    let first = hits.len();
    for row in found {
        let title = row.text(3)?;
        let text = row.text(4)?;
        let source = if text.trim().is_empty() {
            &title
        } else {
            &text
        };
        let snippet = build_snippet(source, words);
        let trip_day = match row.opt_text(5)?.as_deref() {
            Some("day") => Some(SearchTripDay {
                place: 0,
                date: row.opt_text(6)?,
                trip_start: row.opt_text(7)?,
            }),
            _ => None,
        };
        hits.push(SearchHit {
            id: row.id(0)?,
            kind: HitKind::Trip,
            container_id: Some(row.id(1)?),
            container_kind: Some(ContainerKind::Trip),
            container_title: row.text(2)?,
            title,
            number: None,
            card_key: None,
            page: None,
            file: None,
            paper: None,
            trip_day,
            snippet,
        });
    }
    place_trip_days(scope, &mut hits[first..], by).await
}

/// Gives each day of a trip among `hits` its place among the trip's days, read in one
/// statement for their trips, by `by`: whether it ended by then. `scope` is the snapshot
/// the hits were read in, so each day found is among them; one that were not would be
/// left without its day.
async fn place_trip_days(
    scope: &mut Scope<'_>,
    hits: &mut [SearchHit],
    by: Instant,
) -> Result<bool, StoreError> {
    let mut trips: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.trip_day.is_some())
        .filter_map(|hit| hit.container_id.as_deref())
        .collect();
    if trips.is_empty() {
        return Ok(true);
    }
    trips.sort_unstable();
    trips.dedup();
    let sql = day_notes_sql(scope, trips)?;
    let Some(rows) = scope.fetch_all_by(sql, by).await? else {
        return Ok(false);
    };
    let places = places_of(&rows)?;
    for hit in hits {
        hit.trip_day = hit.trip_day.take().and_then(|day| {
            let place = *places.get(&hit.id)?;
            Some(SearchTripDay { place, ..day })
        });
    }
    Ok(true)
}

//! What the knowledge graph of a workspace is read from: the boards, wikis and courses
//! the caller says its reader reads, the cards, pages and units on them, what their
//! bodies name ([`crate::body_links`]) and the values of the cards' relations.
//!
//! The caller asks who reads what ([`Store::graph_containers`] is given what it found);
//! every statement here is held to those containers all the same, and to what no graph
//! shows whoever asks: a diary, a template, a block that is no card, page or unit, a card
//! that is a template of its board's cards, and what is in the trash (which is no longer
//! in `blocks`). Each statement reads at most what it is told to.

use std::collections::HashSet;

use fvoci_model::{BlockType, JsonMap, TEMPLATE_FIELD};

use crate::Store;
use crate::db::{Id, Row, Scope, Sql};
use crate::error::StoreError;

/// How many identifiers one statement is asked about: well under the parameters a
/// statement of PostgreSQL binds.
const ASKED_AT_ONCE: usize = 400;

/// A card, a page or a unit as the graph shows it: no body, and no fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphBlock {
    /// Its identifier.
    pub id: String,
    /// The board, wiki or course it is on.
    pub container_id: String,
    /// A card, a page or a unit.
    pub block_type: BlockType,
    /// Its title.
    pub title: String,
    /// When it was changed last, in milliseconds.
    pub updated_at: i64,
}

/// What the body of a block, or of a comment on it, names, as the graph reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphLink {
    /// The card, page or unit whose body names: for a comment, what it is on.
    pub source_id: String,
    /// The card, page, unit or view named.
    pub target_id: String,
    /// What the block named is.
    pub target_type: BlockType,
    /// The board, wiki or course the block named is on.
    pub target_container_id: String,
}

/// What a page of links read says: the links, and whether there were more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphLinks {
    /// The links, by their source and then their target.
    pub links: Vec<GraphLink>,
    /// Whether there were more than were asked for.
    pub more: bool,
}

/// What [`Store::graph_cards_relating_to`] asks of one board: its identifier, the
/// relation properties it defines, and the cards on it to look for as relation targets.
#[derive(Debug, Clone, Copy)]
pub struct RelationTargets<'a> {
    /// The board's identifier.
    pub board_id: &'a str,
    /// The board's relation property identifiers.
    pub property_ids: &'a [&'a str],
    /// The target cards on the board to match incoming relations against.
    pub target_ids: &'a [&'a str],
}

/// Cards whose relation fields name one of the asked targets, and whether there were more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GraphCards {
    /// Each card as `(card_id, board_id, fields)`, ordered by board then card identifier.
    pub cards: Vec<(String, String, JsonMap)>,
    /// Whether there were more matching cards than were asked for.
    pub more: bool,
}

/// The kinds of container a graph shows, as the literal a statement holds them to.
const SHOWN_KINDS: &str = "('board', 'wiki', 'course', 'journal')";

/// The blocks a graph shows, as the literal a statement holds them to: also what lets
/// the database take the partial index `blocks_container_titled_updated_at_idx`.
const SHOWN_TYPES: &str = "('card', 'page', 'unit', 'journal_entry')";

/// The columns of a [`GraphBlock`], read by [`graph_block`].
const GRAPH_BLOCK_COLUMNS: &str = "id, container_id, type, title, updated_at";

fn graph_block(row: &Row) -> Result<GraphBlock, StoreError> {
    Ok(GraphBlock {
        id: row.id(0)?,
        container_id: row.id(1)?,
        block_type: crate::blocks::block_type_column(row, 2, "type")?,
        title: row.text(3)?,
        updated_at: row.time(4)?,
    })
}

/// Appends `AND <alias>.type IN (...)` for the types among `types` a graph shows, as
/// bound values: an empty list matches nothing.
fn push_types(sql: &mut Sql, column: &'static str, types: &[BlockType]) {
    let shown: Vec<&'static str> = types
        .iter()
        .filter(|kind| {
            matches!(
                kind,
                BlockType::Card | BlockType::Page | BlockType::Unit | BlockType::JournalEntry
            )
        })
        .map(|kind| kind.as_str())
        .collect();
    sql.push(" AND ").push(column);
    if shown.is_empty() {
        sql.push(" IN ('')");
    } else {
        sql.push(" IN (").bind_list(shown).push(")");
    }
}

impl Store {
    /// Those of `container_ids` that a graph of the workspace may show: its boards,
    /// wikis and courses that are no template and are not in the trash. A diary, a
    /// container of another workspace and an identifier of nothing are left out alike.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn graph_containers(
        &self,
        workspace_id: &str,
        container_ids: &[&str],
    ) -> Result<HashSet<String>, StoreError> {
        if container_ids.is_empty() {
            return Ok(HashSet::new());
        }
        self.with_conn(async |scope| {
            let mut shown = HashSet::new();
            for some in container_ids.chunks(ASKED_AT_ONCE) {
                let mut sql = scope.sql([
                    "SELECT id FROM containers WHERE kind IN ",
                    SHOWN_KINDS,
                    " AND is_template = ",
                ]);
                sql.bind(false)
                    .push_bind(" AND workspace_id = ", Id(workspace_id))
                    .push(" AND id IN (")
                    .bind_list(some.iter().map(|id| Id(id)))
                    .push(")");
                for row in scope.fetch_all(sql).await? {
                    shown.insert(row.id(0)?);
                }
            }
            Ok(shown)
        })
        .await
    }

    /// The links between the blocks on `container_ids` (each a container
    /// [`Store::graph_containers`] gave): what the body of each card, page or unit names,
    /// and what the body of a comment on one does, of the cards, pages, units and views
    /// on them. With `center`, only the links from or to what is on that container.
    ///
    /// At most `at_most`, by their source and then their target; [`GraphLinks::more`]
    /// says whether there were more. A link of a card that is a template of its board's
    /// cards, from it or to it, is none. A comment's link is its parent's, which the
    /// caller still asks for ([`Store::graph_blocks`]): a link is told only between two
    /// blocks the graph shows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn graph_links(
        &self,
        container_ids: &[&str],
        center: Option<&str>,
        at_most: usize,
    ) -> Result<GraphLinks, StoreError> {
        if container_ids.is_empty() || at_most == 0 {
            return Ok(GraphLinks::default());
        }
        self.with_conn(async |scope| {
            let mut sql = links_between(scope, container_ids);
            if let Some(center) = center {
                sql.push_bind(" AND (s.container_id = ", Id(center))
                    .push_bind(" OR t.container_id = ", Id(center))
                    .push(")");
            }
            read_links(scope, sql, at_most).await
        })
        .await
    }

    /// The links between the blocks on `container_ids`, as [`Store::graph_links`] reads
    /// them, that touch one of `ids` (cards, pages and units): whose source is one, or is
    /// a comment on one, or whose target is one. What the neighbors of those blocks are
    /// is read from them, one step of a walk of the graph at a time.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn graph_links_touching(
        &self,
        container_ids: &[&str],
        ids: &[&str],
        at_most: usize,
    ) -> Result<GraphLinks, StoreError> {
        if container_ids.is_empty() || ids.is_empty() || at_most == 0 {
            return Ok(GraphLinks::default());
        }
        self.with_conn(async |scope| {
            let mut sql = links_between(scope, container_ids);
            sql.push(" AND (l.source_id IN (")
                .bind_list(ids.iter().map(|id| Id(id)))
                .push(") OR (s.type = 'comment' AND s.parent_id IN (")
                .bind_list(ids.iter().map(|id| Id(id)))
                .push(")) OR l.target_id IN (")
                .bind_list(ids.iter().map(|id| Id(id)))
                .push("))");
            read_links(scope, sql, at_most).await
        })
        .await
    }

    /// The links between the blocks on `container_ids` whose both ends are already among
    /// the chosen nodes: the source is one of `block_ids` (or a comment on one), and the
    /// target is either one of `block_ids` or a view of one of `container_nodes`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn graph_links_among(
        &self,
        container_ids: &[&str],
        block_ids: &[&str],
        container_nodes: &[&str],
        at_most: usize,
    ) -> Result<GraphLinks, StoreError> {
        if container_ids.is_empty() || block_ids.is_empty() || at_most == 0 {
            return Ok(GraphLinks::default());
        }
        self.with_conn(async |scope| {
            let mut sql = links_between(scope, container_ids);
            sql.push(" AND (l.source_id IN (")
                .bind_list(block_ids.iter().map(|id| Id(id)))
                .push(") OR (s.type = 'comment' AND s.parent_id IN (")
                .bind_list(block_ids.iter().map(|id| Id(id)))
                .push(")))");
            if container_nodes.is_empty() {
                sql.push(" AND l.target_id IN (")
                    .bind_list(block_ids.iter().map(|id| Id(id)))
                    .push(")");
            } else {
                sql.push(" AND (l.target_id IN (")
                    .bind_list(block_ids.iter().map(|id| Id(id)))
                    .push(") OR (t.type = 'view' AND t.container_id IN (")
                    .bind_list(container_nodes.iter().map(|id| Id(id)))
                    .push(")))");
            }
            read_links(scope, sql, at_most).await
        })
        .await
    }

    /// The blocks among `ids` that are on `container_ids`, of `types` (of which the
    /// cards, pages and units count), and that a graph shows: no card that is a template
    /// of its board's cards. In no order; an identifier of anything else has none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn graph_blocks(
        &self,
        container_ids: &[&str],
        types: &[BlockType],
        ids: &[&str],
    ) -> Result<Vec<GraphBlock>, StoreError> {
        if container_ids.is_empty() || ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut found = Vec::new();
            for some in ids.chunks(ASKED_AT_ONCE) {
                let mut sql = scope.sql([
                    "SELECT ",
                    GRAPH_BLOCK_COLUMNS,
                    " FROM blocks WHERE type IN ",
                    SHOWN_TYPES,
                ]);
                push_types(&mut sql, "type", types);
                sql.push(" AND container_id IN (")
                    .bind_list(container_ids.iter().map(|id| Id(id)))
                    .push(") AND id IN (")
                    .bind_list(some.iter().map(|id| Id(id)))
                    .push(") AND ")
                    .push(&json_not_template(scope, "fields"));
                for row in &scope.fetch_all(sql).await? {
                    found.push(graph_block(row)?);
                }
            }
            Ok(found)
        })
        .await
    }

    /// The blocks on `container_ids` of `types` a graph shows, as
    /// [`Store::graph_blocks`] holds them, the one changed last first: at most `at_most`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn graph_recent_blocks(
        &self,
        container_ids: &[&str],
        types: &[BlockType],
        at_most: usize,
    ) -> Result<Vec<GraphBlock>, StoreError> {
        if container_ids.is_empty() || at_most == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::try_from(at_most).unwrap_or(i64::MAX);
        self.with_conn(async |scope| {
            let mut sql = scope.sql([
                "SELECT ",
                GRAPH_BLOCK_COLUMNS,
                " FROM blocks WHERE type IN ",
                SHOWN_TYPES,
            ]);
            push_types(&mut sql, "type", types);
            sql.push(" AND container_id IN (")
                .bind_list(container_ids.iter().map(|id| Id(id)))
                .push(") AND ")
                .push(&json_not_template(scope, "fields"))
                .push(" ORDER BY updated_at DESC, id")
                .push_bind(" LIMIT ", limit);
            scope
                .fetch_all(sql)
                .await?
                .iter()
                .map(graph_block)
                .collect()
        })
        .await
    }

    /// The fields of the cards among `card_ids` that are on `board_ids`: what their
    /// relations name is read from them. In no order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn graph_card_fields(
        &self,
        board_ids: &[&str],
        card_ids: &[&str],
    ) -> Result<Vec<(String, JsonMap)>, StoreError> {
        if board_ids.is_empty() || card_ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut found = Vec::new();
            for some in card_ids.chunks(ASKED_AT_ONCE) {
                let mut sql = scope.sql("SELECT id, fields FROM blocks WHERE type = 'card'");
                sql.push(" AND container_id IN (")
                    .bind_list(board_ids.iter().map(|id| Id(id)))
                    .push(") AND id IN (")
                    .bind_list(some.iter().map(|id| Id(id)))
                    .push(")");
                for row in &scope.fetch_all(sql).await? {
                    found.push((row.id(0)?, row.json_map(1, "fields")?));
                }
            }
            Ok(found)
        })
        .await
    }

    /// Non-template cards on each board of `lookups` whose relation property values name
    /// one of that board's `target_ids`, at most `at_most` cards across all boards.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn graph_cards_relating_to(
        &self,
        lookups: &[RelationTargets<'_>],
        at_most: usize,
    ) -> Result<GraphCards, StoreError> {
        if lookups.is_empty() || at_most == 0 {
            return Ok(GraphCards::default());
        }
        self.with_conn(async |scope| {
            let mut cards = Vec::new();
            let mut more = false;
            for lookup in lookups {
                if lookup.property_ids.is_empty() || lookup.target_ids.is_empty() {
                    continue;
                }
                let ask = i64::try_from(at_most.saturating_sub(cards.len()).saturating_add(1))
                    .unwrap_or(i64::MAX);
                let mut sql = scope.sql(
                    "SELECT b.id, b.fields FROM blocks b WHERE b.type = 'card' AND b.container_id = ",
                );
                sql.bind(Id(lookup.board_id))
                    .push(" AND ")
                    .push(&json_not_template(scope, "b.fields"))
                    .push(
                        " AND EXISTS (SELECT 1 FROM jsonb_each(CASE \
                         WHEN jsonb_typeof(b.fields->'properties') = 'object' \
                         THEN b.fields->'properties' ELSE '{}'::jsonb END) AS prop(prop_id, prop_val) \
                         CROSS JOIN LATERAL jsonb_array_elements(CASE \
                         WHEN jsonb_typeof(prop.prop_val) = 'array' \
                         THEN prop.prop_val ELSE '[]'::jsonb END) AS item \
                         WHERE prop.prop_id IN (",
                    )
                    .bind_list(lookup.property_ids.iter().copied())
                    .push(") AND jsonb_typeof(item) = 'object' AND item->>'card' IN (")
                    .bind_list(lookup.target_ids.iter().copied())
                    .push(")) ORDER BY b.id")
                    .push_bind(" LIMIT ", ask);
                for row in &scope.fetch_all(sql).await? {
                    if cards.len() >= at_most {
                        more = true;
                        break;
                    }
                    cards.push((
                        row.id(0)?,
                        lookup.board_id.to_owned(),
                        row.json_map(1, "fields")?,
                    ));
                }
                if more {
                    break;
                }
            }
            Ok(GraphCards { cards, more })
        })
        .await
    }
}

/// The statement of the links between the blocks on `container_ids`, as
/// [`Store::graph_links`] reads them, to which a caller adds what else it holds them to.
fn links_between(scope: &Scope<'_>, container_ids: &[&str]) -> Sql {
    let mut sql = scope.sql(
        "SELECT DISTINCT CASE WHEN s.type = 'comment' THEN s.parent_id ELSE s.id END, t.id, \
         t.type, t.container_id FROM blocks s \
         JOIN body_links l ON l.source_id = s.id",
    );
    sql.push(&scope.same_organization(&[("l", "s")]))
        .push(" JOIN blocks t ON t.id = l.target_id")
        .push(&scope.same_organization(&[("t", "l")]))
        .push(" WHERE s.container_id IN (")
        .bind_list(container_ids.iter().map(|id| Id(id)))
        .push(
            ") AND (s.type IN ('card', 'page', 'unit', 'journal_entry') \
             OR (s.type = 'comment' AND s.parent_id IS NOT NULL)) AND t.container_id IN (",
        )
        .bind_list(container_ids.iter().map(|id| Id(id)))
        .push(") AND t.type IN ('card', 'page', 'unit', 'journal_entry', 'view') AND ")
        .push(&json_not_template(scope, "s.fields"))
        .push(" AND ")
        .push(&json_not_template(scope, "t.fields"));
    sql
}

/// Reads the links `sql` selects ([`links_between`]), by their source and then their
/// target: at most `at_most`, and whether there were more.
async fn read_links(
    scope: &mut Scope<'_>,
    mut sql: Sql,
    at_most: usize,
) -> Result<GraphLinks, StoreError> {
    let limit = i64::try_from(at_most.saturating_add(1)).unwrap_or(i64::MAX);
    sql.push(" ORDER BY 1, 2").push_bind(" LIMIT ", limit);
    let rows = scope.fetch_all(sql).await?;
    let mut links = Vec::with_capacity(rows.len().min(at_most));
    for row in &rows {
        links.push(GraphLink {
            source_id: row.id(0)?,
            target_id: row.id(1)?,
            target_type: crate::blocks::block_type_column(row, 2, "type")?,
            target_container_id: row.id(3)?,
        });
    }
    let more = links.len() > at_most;
    links.truncate(at_most);
    Ok(GraphLinks { links, more })
}

/// Whether the member `isTemplate` of the JSON in `column` is anything but `true`.
fn json_not_template(scope: &Scope<'_>, column: &'static str) -> crate::db::SqlFragment {
    scope.json_is_not_true(column, TEMPLATE_FIELD)
}

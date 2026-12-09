//! Questions of the notes: the pages a declarative question finds
//! ([`Store::query_notes`]), the texts that may mention a note without a link to it
//! ([`Store::mention_candidates`]), and the pages called by another name
//! ([`Store::pages_by_alias`]).
//!
//! Nothing here asks who reads: a caller gives the wikis and boards the asker reads,
//! and every value of a question is bound, never written into the statement. The tables
//! of front matter are behind a wall whose condition names no organization, so each
//! statement on them binds the organization besides, which their indexes begin with.

use fvoci_model::knowledge::{
    FilterOp, NoteQuery, NoteSort, NoteSortDir, PropertyFilter, PropertyScalar, name_key, tag_key,
};
use fvoci_model::{Block, BlockType, Body};

use super::front_matter::push_org;
use crate::Store;
use crate::db::{Id, Param, Scope, Sql};
use crate::error::StoreError;

/// The most texts a search for mentions reads: those changed last, of the boards,
/// wikis and courses it is given. Past that a mention is not looked for.
const MENTION_SCAN_MAX: i64 = 5000;

/// The most texts a search for mentions brings back to be read closer.
const MENTION_CANDIDATES_MAX: i64 = 200;

/// A text that may mention a note: its block (with body) and the words of its body.
#[derive(Debug, Clone, PartialEq)]
pub struct MentionCandidate {
    /// The card, page or unit, with its identifier, type, title, board and body.
    pub block: Block,
    /// The words of its body, a line a paragraph.
    pub text: String,
}

impl Store {
    /// The pages of the wikis `wiki_ids` (of the workspace `workspace_id`) that the
    /// question finds, in its order, at most its limit, each with its title, its board,
    /// its times and of its fields its icon and front matter alone; and whether there
    /// were more.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn query_notes(
        &self,
        workspace_id: &str,
        wiki_ids: &[&str],
        query: &NoteQuery,
    ) -> Result<(Vec<Block>, bool), StoreError> {
        if wiki_ids.is_empty() {
            return Ok((Vec::new(), false));
        }
        self.with_conn(async |scope| {
            let sql = note_query_sql(scope, workspace_id, wiki_ids, query)?;
            let rows = scope.fetch_all(sql).await?;
            let limit = usize::try_from(query.limit).unwrap_or(usize::MAX);
            let truncated = rows.len() > limit;
            let mut found = Vec::with_capacity(rows.len().min(limit));
            for row in rows.iter().take(limit) {
                let mut fields = fvoci_model::JsonMap::new();
                for (index, name) in [(5, "frontmatter"), (6, "icon")] {
                    let value = row.json(index, "fields")?;
                    if !value.is_null() {
                        fields.insert(name.to_owned(), value);
                    }
                }
                found.push(Block {
                    id: row.id(0)?,
                    title: row.text(1)?,
                    container_id: row.id(2)?,
                    created_at: row.time(3)?,
                    updated_at: row.time(4)?,
                    block_type: BlockType::Page,
                    fields,
                    ..Block::default()
                });
            }
            Ok((found, truncated))
        })
        .await
    }

    /// The cards, pages and units of the containers whose body's words hold one of
    /// `terms` (their ASCII letters of either case) and whose body names no block
    /// `target_id`, the target itself and templates left out: of the 5000 changed last
    /// (`MENTION_SCAN_MAX`), at most 200 (`MENTION_CANDIDATES_MAX`), the one changed
    /// last first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn mention_candidates(
        &self,
        container_ids: &[&str],
        target_id: &str,
        terms: &[String],
    ) -> Result<Vec<MentionCandidate>, StoreError> {
        if container_ids.is_empty() || terms.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT b.id, b.type, b.title, b.container_id, b.body_text, b.body FROM \
                 (SELECT id, org_id, type, title, container_id, body_text, body, updated_at \
                  FROM blocks WHERE container_id IN (",
            );
            sql.bind_list(container_ids.iter().map(|id| Id(id)))
                .push(") AND type IN ('card', 'page', 'unit') AND body_text IS NOT NULL")
                .push_bind(" AND id <> ", Id(target_id))
                .push(" AND ")
                .push(&scope.json_is_not_true("fields", fvoci_model::TEMPLATE_FIELD))
                .push(" ORDER BY updated_at DESC, id")
                .push_bind(" LIMIT ", MENTION_SCAN_MAX)
                .push(") AS b WHERE (");
            for (index, term) in terms.iter().enumerate() {
                sql.push(if index == 0 { "" } else { " OR " })
                    .push_bind(
                        "strpos(lower(b.body_text COLLATE \"C\"), ",
                        term.to_ascii_lowercase(),
                    )
                    .push(") > 0");
            }
            sql.push(
                ") AND NOT EXISTS (SELECT 1 FROM body_links AS l \
                 WHERE l.source_id = b.id AND l.org_id = b.org_id AND l.target_id = ",
            )
            .bind(Id(target_id))
            .push(") ORDER BY b.updated_at DESC, b.id")
            .push_bind(" LIMIT ", MENTION_CANDIDATES_MAX);
            let mut found = Vec::new();
            for row in scope.fetch_all(sql).await? {
                let body = match row.json(5, "body")? {
                    serde_json::Value::Null => None,
                    document => Some(Body::from_stored(document)),
                };
                found.push(MentionCandidate {
                    block: Block {
                        id: row.id(0)?,
                        block_type: crate::blocks::block_type_column(&row, 1, "type")?,
                        title: row.text(2)?,
                        container_id: row.id(3)?,
                        body,
                        ..Block::default()
                    },
                    text: row.text(4)?,
                });
            }
            Ok(found)
        })
        .await
    }

    /// The pages of the wikis `wiki_ids` of the workspace one of whose other names has
    /// every word of `words` (folded, [`name_key`]), each once with the first such name,
    /// at most `limit`, the one changed last first; without their bodies. A word with a
    /// NUL in it, which no name holds and PostgreSQL refuses in text, finds nothing.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn pages_by_alias(
        &self,
        workspace_id: &str,
        wiki_ids: &[&str],
        words: &[String],
        limit: usize,
    ) -> Result<Vec<(Block, String)>, StoreError> {
        if wiki_ids.is_empty() || words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        if words.iter().any(|word| word.contains('\0')) {
            return Ok(Vec::new());
        }
        let max = limit;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.with_conn(async |scope| {
            let sql = alias_search_sql(scope, workspace_id, wiki_ids, words, limit);
            let mut found: Vec<(Block, String)> = Vec::new();
            for row in scope.fetch_all(sql).await? {
                if found.len() >= max {
                    break;
                }
                let id = row.id(1)?;
                if found.iter().any(|(block, _)| block.id == id) {
                    continue;
                }
                found.push((
                    Block {
                        id,
                        container_id: row.id(2)?,
                        block_type: BlockType::Page,
                        title: row.text(3)?,
                        fields: row.json_map(4, "fields")?,
                        updated_at: row.time(5)?,
                        ..Block::default()
                    },
                    row.text(0)?,
                ));
            }
            Ok(found)
        })
        .await
    }
}

/// The search of the other names of the pages of the wikis: by the index of the names of
/// the workspace, which the organization and the workspace begin.
pub(crate) fn alias_search_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    wiki_ids: &[&str],
    words: &[String],
    limit: i64,
) -> Sql {
    let mut sql = scope.sql(
        "SELECT DISTINCT ON (b.updated_at, b.id) \
         a.alias, b.id, b.container_id, b.title, b.fields, b.updated_at \
         FROM page_aliases AS a JOIN blocks AS b ON b.id = a.block_id AND b.org_id = a.org_id \
         WHERE a.workspace_id = ",
    );
    sql.bind(Id(workspace_id));
    push_org(scope, &mut sql, "a.org_id");
    sql.push(" AND a.container_id IN (")
        .bind_list(wiki_ids.iter().map(|id| Id(id)))
        .push(")");
    for word in words {
        sql.push_bind(" AND strpos(a.alias_lower, ", name_key(word))
            .push(") > 0");
    }
    sql.push(" ORDER BY b.updated_at DESC, b.id, a.alias_lower")
        .push_bind(" LIMIT ", limit);
    sql
}

/// The statement of a question of the notes: its tag by the index of the tags of the
/// workspace, its rules on the properties of the pages, its order, and one page past
/// its limit, which says whether there are more.
pub(crate) fn note_query_sql(
    scope: &Scope<'_>,
    workspace_id: &str,
    wiki_ids: &[&str],
    query: &NoteQuery,
) -> Result<Sql, StoreError> {
    let mut sql = scope.sql(
        "SELECT b.id, b.title, b.container_id, b.created_at, b.updated_at, \
         b.fields -> 'frontmatter', b.fields -> 'icon' \
         FROM blocks AS b LEFT JOIN page_properties AS p \
         ON p.block_id = b.id AND p.org_id = b.org_id WHERE b.container_id IN (",
    );
    sql.bind_list(wiki_ids.iter().map(|id| Id(id)))
        .push(") AND b.type = 'page'");
    if !query.tag_prefix.is_empty() {
        let tag = tag_key(&query.tag_prefix);
        sql.push(" AND b.id IN (SELECT t.block_id FROM page_tags AS t WHERE t.workspace_id = ")
            .bind(Id(workspace_id));
        push_org(scope, &mut sql, "t.org_id");
        // `0` follows `/`: the tag and the tags below it lie from `tag` up to `tag0` by
        // bytes, the bounds the index is read by; what else lies there (`tag-x`) is not.
        sql.push_bind(" AND t.tag ~>=~ ", tag.clone())
            .push_bind(" AND t.tag ~<~ ", format!("{tag}0"))
            .push_bind(" AND (t.tag = ", tag.clone())
            .push_bind(" OR t.tag ~>=~ ", format!("{tag}/"))
            .push("))");
    }
    for filter in &query.property_filters {
        push_filter(&mut sql, filter)?;
    }
    let dir = match query.sort_dir {
        NoteSortDir::Asc => " ASC",
        NoteSortDir::Desc => " DESC",
    };
    match &query.sort_by {
        NoteSort::UpdatedAt => sql.push(" ORDER BY b.updated_at").push(dir),
        NoteSort::CreatedAt => sql.push(" ORDER BY b.created_at").push(dir),
        NoteSort::Title => sql.push(" ORDER BY b.title COLLATE \"C\"").push(dir),
        NoteSort::Property(key) => sql
            .push_bind(" ORDER BY p.properties -> ", name_key(key))
            .push(" -> 'value'")
            .push(dir)
            .push(" NULLS LAST"),
    };
    sql.push(", b.id")
        .push_bind(" LIMIT ", i64::from(query.limit) + 1);
    Ok(sql)
}

/// The condition of one rule of a property, its name and value bound.
fn push_filter(sql: &mut Sql, filter: &PropertyFilter) -> Result<(), StoreError> {
    let key = name_key(&filter.key);
    match (filter.op, &filter.value) {
        (FilterOp::Exists, _) => {
            sql.push_bind(" AND jsonb_exists(p.properties, ", key)
                .push(")");
        }
        (FilterOp::Eq | FilterOp::Neq, Some(value)) => {
            sql.push(if filter.op == FilterOp::Neq {
                " AND NOT COALESCE("
            } else {
                " AND COALESCE("
            });
            match value {
                PropertyScalar::Text(text) => sql
                    .push_bind("lower((p.properties -> ", key)
                    .push(" ->> 'value') COLLATE \"C\") = ")
                    .bind(text.to_ascii_lowercase()),
                other => sql
                    .push_bind("p.properties -> ", key)
                    .push(" -> 'value' = ")
                    .bind(Param::jsonb(&other.to_json())?),
            };
            sql.push(", false)");
        }
        (FilterOp::Contains, Some(PropertyScalar::Text(text))) => {
            sql.push_bind(" AND strpos(lower((p.properties -> ", key)
                .push(" ->> 'value') COLLATE \"C\"), ")
                .bind(text.to_ascii_lowercase())
                .push(") > 0");
        }
        (FilterOp::Gte | FilterOp::Lte, Some(value)) => {
            let compare = if filter.op == FilterOp::Gte {
                " >= "
            } else {
                " <= "
            };
            match value {
                PropertyScalar::Number(_) => sql
                    .push_bind(" AND jsonb_typeof(p.properties -> ", key.clone())
                    .push(" -> 'value') = 'number' AND p.properties -> ")
                    .bind(key)
                    .push(" -> 'value'")
                    .push(compare)
                    .bind(Param::jsonb(&value.to_json())?),
                _ => sql
                    .push_bind(" AND jsonb_typeof(p.properties -> ", key.clone())
                    .push(" -> 'value') = 'string' AND (p.properties -> ")
                    .bind(key)
                    .push(" ->> 'value') COLLATE \"C\"")
                    .push(compare)
                    .bind(match value {
                        PropertyScalar::Text(text) => text.clone(),
                        _ => String::new(),
                    }),
            };
        }
        // A rule without the value it needs was refused before it was asked.
        _ => {
            sql.push(" AND false");
        }
    }
    Ok(())
}

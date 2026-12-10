//! SQL-gated workspace Q&A snippet retrieval.
//!
//! Every privacy and permission rule (`org_wall` RLS, `workspace_id`, `deleted_at IS NULL`,
//! `organizations.kind <> 'personal'`, `containers.kind <> 'diary'`, non-template filter,
//! and caller `ContainerPermission::View` via open visibility, direct membership, or
//! active team role) is enforced inside PostgreSQL before any row leaves the database.

use std::time::Instant;

use fvoci_model::ai::{AI_WORKSPACE_MAX_SNIPPETS, WorkspaceAiKind};
use fvoci_model::{
    BlockType, ContainerKind, ContainerVisibility, OrgKind, TEMPLATE_FIELD, WorkspaceRole,
};
use unicode_normalization::UnicodeNormalization as _;

use crate::Store;
use crate::db::{FromRow, Id, Row, Scope, Sql};
use crate::error::StoreError;

/// The most characters of a block's body that are read, scored and returned: what lies
/// past them is neither searched nor sent, so that the work of one row is bounded
/// however long the body is.
const MAX_FETCHED_BODY_CHARS: i64 = 60_000;

/// Maximum query terms bound into a single relevance-scoring SQL statement.
const MAX_QUERY_TERMS: usize = 12;

/// Input parameters for SQL-level workspace AI snippet retrieval, owned so that the
/// statement can run in a task of its own.
#[derive(Debug, Clone)]
pub struct WorkspaceAiQuery {
    /// Target workspace UUID.
    pub workspace_id: String,
    /// Authenticated caller user UUID (must be a non-guest workspace member).
    pub user_id: String,
    /// Optional explicit container UUIDs to restrict retrieval (empty means workspace-wide).
    pub scope_container_ids: Vec<String>,
    /// Allowed container kinds (subset of board, wiki, course; never diary).
    pub include_kinds: Vec<WorkspaceAiKind>,
    /// Non-empty normalized query terms used to filter and rank snippets.
    pub terms: Vec<String>,
    /// Maximum snippets returned (clamped to [`AI_WORKSPACE_MAX_SNIPPETS`]).
    pub limit: usize,
}

/// One authorized workspace document matched in SQL for AI Q&A context assembly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceAiSnippet {
    /// Identifier of the card, wiki page, or course unit.
    pub block_id: String,
    /// Identifier of its board, wiki, or course container.
    pub container_id: String,
    /// Container kind (`board`, `wiki`, or `course` — never `diary`).
    pub container_kind: WorkspaceAiKind,
    /// Display title of the container.
    pub container_title: String,
    /// Display title of the block.
    pub title: String,
    /// Bounded plain text of the block's body (`<= 60,000` chars).
    pub body_text: String,
}

impl FromRow for WorkspaceAiSnippet {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        let kind_text = row.text(2)?;
        let container_kind = crate::container_kinds::kind_from_text(&kind_text)?;
        let kind = WorkspaceAiKind::from_container_kind(container_kind).ok_or_else(|| {
            StoreError::Corrupt {
                column: "kind",
                reason: format!("disallowed workspace AI container kind {kind_text:?}"),
            }
        })?;
        Ok(Self {
            block_id: row.id(0)?,
            container_id: row.id(1)?,
            container_kind: kind,
            container_title: row.text(3)?,
            title: row.text(4)?,
            body_text: row.text(5)?,
        })
    }
}

impl Store {
    /// Retrieves up to `query.limit` (capped at [`AI_WORKSPACE_MAX_SNIPPETS`]) highest-relevance
    /// readable non-diary snippets in `query.workspace_id` for `query.user_id`, unless the
    /// statement runs past `by`: then the database stops it and `None` is returned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] for an unscoped handle and
    /// [`StoreError::Database`] if the query fails otherwise than by the time.
    pub async fn retrieve_workspace_ai_snippets(
        &self,
        query: &WorkspaceAiQuery,
        by: Instant,
    ) -> Result<Option<Vec<WorkspaceAiSnippet>>, StoreError> {
        let terms: Vec<String> = query
            .terms
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty() && !term.contains('\0'))
            .take(MAX_QUERY_TERMS)
            .map(str::to_owned)
            .collect();
        let limit = query.limit.min(AI_WORKSPACE_MAX_SNIPPETS);
        if terms.is_empty() || query.include_kinds.is_empty() || limit == 0 {
            return Ok(Some(Vec::new()));
        }
        self.with_conn(async |scope| {
            let sql = build_retrieval_sql(scope, query, &terms, limit)?;
            let Some(rows) = scope.fetch_all_by(sql, by).await? else {
                return Ok(None);
            };
            rows.iter()
                .map(WorkspaceAiSnippet::from_row)
                .collect::<Result<Vec<_>, _>>()
                .map(Some)
        })
        .await
    }
}

/// The statement of [`Store::retrieve_workspace_ai_snippets`]. The readable blocks are
/// read in a subquery that `OFFSET 0` keeps whole, which folds each title and the
/// bounded prefix of each body to lower case once per row; the score of every term is
/// then a `strpos` over those folded columns, not another fold of the whole body.
fn build_retrieval_sql(
    scope: &Scope<'_>,
    query: &WorkspaceAiQuery,
    terms: &[String],
    limit: usize,
) -> Result<Sql, StoreError> {
    let org = scope.org()?;
    let no_template = scope.json_is_not_true("b.fields", TEMPLATE_FIELD);
    let mut sql = scope.sql(
        "SELECT id, container_id, kind, container_title, title, body FROM \
         (SELECT id, container_id, kind, container_title, title, body, updated_at, (",
    );
    push_relevance_score(&mut sql, terms);
    sql.push(
        ") AS score FROM (SELECT b.id, b.container_id, c.kind, c.title AS container_title, \
         b.title, b.updated_at, SUBSTR(COALESCE(b.body_text, ''), 1, ",
    );
    sql.bind(MAX_FETCHED_BODY_CHARS)
        .push(
            "::integer) AS body, lower(b.title COLLATE \"C\") AS title_folded, \
             lower(SUBSTR(COALESCE(b.body_text, ''), 1, ",
        )
        .bind(MAX_FETCHED_BODY_CHARS)
        .push(
            "::integer) COLLATE \"C\") AS body_folded, \
             lower(c.title COLLATE \"C\") AS container_title_folded \
             FROM blocks AS b JOIN containers AS c ON c.id = b.container_id",
        )
        .push(&scope.same_organization(&[("c", "b")]))
        .push(" JOIN workspaces AS w ON w.id = c.workspace_id")
        .push(&scope.same_organization(&[("w", "c")]))
        .push(" JOIN organizations AS o ON o.id = w.org_id")
        .push(" JOIN workspace_members AS wm ON wm.workspace_id = w.id")
        .push(&scope.same_organization(&[("wm", "w")]))
        .push_bind(" AND wm.user_id = ", Id(&query.user_id))
        .push_bind(" AND wm.role <> ", WorkspaceRole::Guest.as_str())
        .push_bind(" WHERE w.id = ", Id(&query.workspace_id))
        .push_bind(" AND w.org_id = ", org)
        .push(" AND w.deleted_at IS NULL AND o.deleted_at IS NULL")
        .push_bind(" AND o.kind <> ", OrgKind::Personal.as_str())
        .push_bind(" AND c.is_template = ", false)
        .push_bind(" AND c.is_builtin = ", false)
        // Hard SQL Diary exclusion: a diary container is never eligible for AI retrieval.
        .push_bind(" AND c.kind <> ", ContainerKind::Diary.as_str())
        .push(" AND c.kind IN (")
        .bind_list(query.include_kinds.iter().map(|kind| kind.as_str()))
        .push(") AND b.type IN (")
        .bind_list([
            BlockType::Card.as_str(),
            BlockType::Page.as_str(),
            BlockType::Unit.as_str(),
        ])
        .push(") AND ")
        .push(&no_template);

    push_container_view_gate(&mut sql, scope, &query.user_id);

    if !query.scope_container_ids.is_empty() {
        sql.push(" AND c.id IN (")
            .bind_list(query.scope_container_ids.iter().map(|id| Id(id)))
            .push(")");
    }

    sql.push(
        " OFFSET 0) AS readable) AS scored WHERE score > 0 \
         ORDER BY score DESC, updated_at DESC, id ASC LIMIT ",
    )
    .bind(i64::try_from(limit).unwrap_or(8));
    Ok(sql)
}

/// Enforces `ContainerPermission::View` in SQL: open container for a workspace worker,
/// direct `container_members` row, or active inherited `container_teams` role.
fn push_container_view_gate(sql: &mut Sql, scope: &Scope<'_>, user_id: &str) {
    sql.push_bind(" AND (c.visibility = ", ContainerVisibility::Open.as_str())
        .push(
            " OR EXISTS (SELECT 1 FROM container_members AS cm \
             WHERE cm.container_id = c.id",
        )
        .push(&scope.same_organization(&[("cm", "c")]))
        .push_bind(" AND cm.user_id = ", Id(user_id))
        .push(") OR EXISTS (SELECT 1 FROM container_teams AS ct JOIN ")
        .push(&crate::teams::present_members(scope))
        .push(
            " AS tm ON tm.team_id = ct.team_id \
             AND tm.org_id = ct.org_id \
             AND tm.workspace_id = ct.workspace_id \
             WHERE ct.container_id = c.id AND ct.workspace_id = c.workspace_id",
        )
        .push(&scope.same_organization(&[("ct", "c")]))
        .push_bind(" AND tm.user_id = ", Id(user_id))
        .push("))");
}

fn push_relevance_score(sql: &mut Sql, terms: &[String]) {
    for (index, term) in terms.iter().enumerate() {
        if index > 0 {
            sql.push(" + ");
        }
        sql.push("(CASE WHEN ");
        push_holds(sql, "title_folded", term);
        sql.push(" THEN 3 ELSE 0 END + CASE WHEN ");
        push_holds(sql, "body_folded", term);
        sql.push(" THEN 2 ELSE 0 END + CASE WHEN ");
        push_holds(sql, "container_title_folded", term);
        sql.push(" THEN 1 ELSE 0 END)");
    }
}

/// Whether the folded `column` holds `word`, composed or decomposed: the column was
/// folded with `lower(… COLLATE "C")`, which folds ASCII letters alone, as the word is.
fn push_holds(sql: &mut Sql, column: &'static str, word: &str) {
    let composed: String = word.to_ascii_lowercase().nfc().collect();
    let decomposed: String = composed.nfd().collect();
    let has_decomposed = decomposed != composed;
    sql.push("(");
    push_holds_needle(sql, column, composed);
    if has_decomposed {
        sql.push(" OR ");
        push_holds_needle(sql, column, decomposed);
    }
    sql.push(")");
}

fn push_holds_needle(sql: &mut Sql, column: &'static str, needle: String) {
    sql.push_bind(["strpos(", column, ", "], needle)
        .push(") > 0");
}

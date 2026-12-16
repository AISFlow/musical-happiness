//! The links by title of the pages' bodies that wait for their page
//! (`unresolved_wiki_links`): made from each page's body with every write of it
//! ([`refresh`]), and taken away when a page of the wiki comes to be called by the
//! title, by its own or by another name.
//!
//! A title is looked up in the page's wiki alone, whatever the case of its letters: a
//! page's title, then its other names (`page_aliases`). A title of a letter whose case
//! the database does not fold (`lower()` folds ASCII letters under the collation `C`)
//! is compared with every title of the wiki, which only such a title asks for.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use fvoci_model::knowledge::{frontmatter_of, name_key, wiki_link_titles};
use fvoci_model::{Block, BlockType, is_id};

use super::front_matter::{push_org, wiki_workspace};
use crate::Store;
use crate::block_derived::{Before, Refreshing};
use crate::db::{Id, Ids, Scope};
use crate::error::StoreError;

/// The names a page is called by, as links by title look them up: its title and its
/// other names, each folded ([`name_key`]).
pub(crate) fn names_of(block: &Block) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = frontmatter_of(&block.fields)
        .aliases
        .iter()
        .map(|alias| name_key(alias))
        .collect();
    let title = block.title.trim();
    if !title.is_empty() {
        names.insert(name_key(title));
    }
    names
}

/// Whether a folded name holds a letter of a case the database's `lower()` does not
/// fold: a letter outside ASCII that has a case.
fn folds_beyond_ascii(name: &str) -> bool {
    name.chars()
        .any(|c| !c.is_ascii() && (c.is_lowercase() || c.is_uppercase()))
}

/// Brings the links by title the page waits on, and those that wait for it, up to the
/// page as it was just written.
pub(crate) async fn refresh(
    scope: &mut Scope<'_>,
    block: &Block,
    before: Before<'_>,
    _: Refreshing,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::Page {
        return Ok(());
    }
    let names = names_of(block);
    let named_anew = match before {
        Before::Absent => true,
        Before::Stored(stored) => {
            names_of(stored) != names || stored.container_id != block.container_id
        }
        Before::Unknown | Before::Unchanged => false,
    };
    if named_anew && !names.is_empty() {
        let mut sql = scope.sql("DELETE FROM unresolved_wiki_links WHERE container_id = ");
        sql.bind(Id(&block.container_id));
        push_org(scope, &mut sql, "org_id");
        sql.push(" AND target_title_lower IN (")
            .bind_list(names.iter().map(String::as_str))
            .push(")");
        scope.execute(sql).await?;
    }
    let titles = block.body.as_ref().map_or_else(Vec::new, wiki_link_titles);
    let had_none = match before {
        Before::Absent => true,
        Before::Stored(stored) => stored.body.as_ref().is_none_or(|body| {
            stored.container_id == block.container_id && wiki_link_titles(body).is_empty()
        }),
        Before::Unknown | Before::Unchanged => false,
    };
    if titles.is_empty() && had_none {
        return Ok(());
    }
    let mut waiting: BTreeMap<String, String> = titles
        .into_iter()
        .map(|title| (name_key(&title), title))
        .collect();
    for named in pages_named(scope, &block.container_id, waiting.keys())
        .await?
        .into_keys()
    {
        waiting.remove(&named);
    }
    put_down(scope, block, &waiting).await
}

/// Of the folded titles, those a page of the wiki is called by, each with the page: by
/// its title first (the one made first of two called so), then by another name.
pub(crate) async fn pages_named<'a>(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    keys: impl Iterator<Item = &'a String>,
) -> Result<BTreeMap<String, String>, StoreError> {
    let keys: Vec<&String> = keys.collect();
    let mut named = BTreeMap::new();
    if keys.is_empty() {
        return Ok(named);
    }
    let mut sql = scope.sql("SELECT title, id FROM blocks WHERE container_id = ");
    sql.bind(Id(wiki_id))
        .push(" AND type = 'page' AND lower(title COLLATE \"C\") IN (")
        .bind_list(keys.iter().map(|key| key.as_str()))
        .push(") ORDER BY created_at, id");
    for row in scope.fetch_all(sql).await? {
        named.entry(name_key(&row.text(0)?)).or_insert(row.id(1)?);
    }
    if keys
        .iter()
        .any(|key| !named.contains_key(*key) && folds_beyond_ascii(key))
    {
        let mut sql = scope.sql("SELECT title, id FROM blocks WHERE container_id = ");
        sql.bind(Id(wiki_id))
            .push(" AND type = 'page' ORDER BY created_at, id");
        for row in scope.fetch_all(sql).await? {
            let key = name_key(&row.text(0)?);
            if keys.iter().any(|wanted| **wanted == key) {
                named.entry(key).or_insert(row.id(1)?);
            }
        }
    }
    let mut sql = scope.sql("SELECT alias_lower, block_id FROM page_aliases WHERE container_id = ");
    sql.bind(Id(wiki_id));
    push_org(scope, &mut sql, "org_id");
    sql.push(" AND alias_lower IN (")
        .bind_list(keys.iter().map(|key| key.as_str()))
        .push(") ORDER BY block_id");
    for row in scope.fetch_all(sql).await? {
        named.entry(row.text(0)?).or_insert(row.id(1)?);
    }
    Ok(named)
}

/// Makes the rows of the page's links by title that wait those of `waiting`, by their
/// folded titles: the others go, the new ones are written.
async fn put_down(
    scope: &mut Scope<'_>,
    block: &Block,
    waiting: &BTreeMap<String, String>,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "SELECT target_title_lower, container_id FROM unresolved_wiki_links \
         WHERE source_block_id = ",
    );
    sql.bind(Id(&block.id));
    push_org(scope, &mut sql, "org_id");
    let mut held = BTreeSet::new();
    let mut moved = false;
    for row in scope.fetch_all(sql).await? {
        held.insert(row.text(0)?);
        moved |= row.id(1)? != block.container_id;
    }
    let gone: Vec<&str> = held
        .iter()
        .filter(|key| moved || !waiting.contains_key(*key))
        .map(String::as_str)
        .collect();
    if !gone.is_empty() {
        let mut sql = scope.sql("DELETE FROM unresolved_wiki_links WHERE source_block_id = ");
        sql.bind(Id(&block.id));
        push_org(scope, &mut sql, "org_id");
        sql.push(" AND target_title_lower IN (")
            .bind_list(gone.iter().copied())
            .push(")");
        scope.execute(sql).await?;
    }
    let new: Vec<(&String, &String)> = waiting
        .iter()
        .filter(|(key, _)| moved || !held.contains(*key))
        .collect();
    if new.is_empty() {
        return Ok(());
    }
    let Some(workspace_id) = wiki_workspace(scope, &block.container_id).await? else {
        return Ok(());
    };
    let mut sql = scope.sql(
        "INSERT INTO unresolved_wiki_links \
         (workspace_id, container_id, source_block_id, target_title_lower, target_title) VALUES ",
    );
    for (index, (key, title)) in new.into_iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(&workspace_id))
            .push_bind(", ", Id(&block.container_id))
            .push_bind(", ", Id(&block.id))
            .push_bind(", ", key.as_str())
            .push_bind(", ", title.as_str())
            .push(")");
    }
    sql.push(" ON CONFLICT DO NOTHING");
    scope.execute(sql).await?;
    Ok(())
}

/// The most candidate pages scanned when linking stubs to an already-existing page.
const FOUND_STUB_SCAN_MAX: i64 = 500;

/// A page made, or found, for a link by title that waits for it ([`Store::page_for_stub`]).
#[derive(Debug, Clone, PartialEq)]
pub enum StubOutcome {
    /// The page of the wiki already called so, as it is stored.
    Found {
        /// The existing page.
        page: Block,
        /// The pages of the wiki whose bodies still hold a link by the stub's title.
        sources: Vec<String>,
    },
    /// The page made now.
    Made {
        /// The page as it is stored, with the siblings numbered anew for it.
        written: crate::Written,
        /// The pages of the wiki whose links by its title waited for it.
        sources: Vec<String>,
    },
}

/// Pages of `wiki_id` (other than `target_id`) whose bodies currently hold a link by
/// title matching folded `key`.
async fn sources_linking_stub(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    target_id: &str,
    key: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT id, body FROM blocks WHERE container_id = ");
    sql.bind(Id(wiki_id))
        .push_bind(" AND type = 'page' AND id <> ", Id(target_id))
        .push(
            " AND body_text IS NOT NULL \
             AND strpos(body_text, '[[') > 0 AND strpos(body_text, ']]') > 0",
        );
    if !folds_beyond_ascii(key) {
        sql.push_bind(" AND strpos(lower(body_text COLLATE \"C\"), ", key)
            .push(") > 0");
    }
    sql.push(" ORDER BY id")
        .push_bind(" LIMIT ", FOUND_STUB_SCAN_MAX);
    let mut sources = Vec::new();
    for row in scope.fetch_all(sql).await? {
        let id = row.id(0)?;
        let Some(body) = row.opt_body(1, "body")? else {
            continue;
        };
        if wiki_link_titles(&body)
            .iter()
            .any(|title| name_key(title) == key)
        {
            sources.push(id);
        }
    }
    Ok(sources)
}

impl Store {
    /// The page of the wiki called `new.title` (by its title or another name, whatever
    /// the case of its letters), or one made so as [`Store::create_page`] makes it, under
    /// the wiki's lock: of two asked at once, the second finds the first. A page made
    /// takes the place of the links by its title of the wiki, which are told of.
    ///
    /// # Errors
    ///
    /// The errors of [`Store::create_page`].
    pub async fn page_for_stub(
        &self,
        wiki_id: &str,
        new: &fvoci_model::NewPage,
        limits: fvoci_model::PageLimits,
        user_id: &str,
    ) -> Result<StubOutcome, StoreError> {
        let key = name_key(new.title.trim());
        self.transaction(async |scope| {
            let Some(kind) = crate::containers::lock_container_of_kind(scope, wiki_id).await?
            else {
                return Err(StoreError::not_found(format_args!("board ID={wiki_id}")));
            };
            let named = pages_named(scope, wiki_id, std::iter::once(&key)).await?;
            if let Some(page_id) = named.get(&key) {
                let page = crate::blocks::find_block(scope, page_id)
                    .await?
                    .ok_or_else(|| StoreError::not_found(format_args!("page ID={page_id}")))?;
                let sources = sources_linking_stub(scope, wiki_id, page_id, &key).await?;
                return Ok(StubOutcome::Found { page, sources });
            }
            let mut sql = scope
                .sql("SELECT source_block_id FROM unresolved_wiki_links WHERE container_id = ");
            sql.bind(Id(wiki_id));
            push_org(scope, &mut sql, "org_id");
            sql.push_bind(" AND target_title_lower = ", key.as_str())
                .push(" ORDER BY source_block_id");
            let mut sources = Vec::new();
            for row in scope.fetch_all(sql).await? {
                sources.push(row.id(0)?);
            }
            let written =
                super::make_page(scope, wiki_id, kind, new, None, limits, user_id).await?;
            Ok(StubOutcome::Made { written, sources })
        })
        .await
    }

    /// Reads the live pages of `wiki_id` among `page_ids` in one connection checkout,
    /// keyed by block identifier. Missing, deleted, or non-page identifiers are omitted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn pages_of_wiki(
        &self,
        wiki_id: &str,
        page_ids: &[&str],
    ) -> Result<HashMap<String, Block>, StoreError> {
        const PAGE_BATCH_MAX: usize = 500;
        let mut seen = HashSet::with_capacity(page_ids.len());
        let unique: Vec<&str> = page_ids
            .iter()
            .copied()
            .filter(|id| is_id(id) && seen.insert(*id))
            .collect();
        if unique.is_empty() || !is_id(wiki_id) {
            return Ok(HashMap::new());
        }
        self.with_conn(async |scope| {
            let mut found = HashMap::with_capacity(unique.len());
            for chunk in unique.chunks(PAGE_BATCH_MAX) {
                let mut sql = crate::blocks::select_blocks(scope);
                sql.push_bind(" WHERE container_id = ", Id(wiki_id))
                    .push_bind(" AND type = ", BlockType::Page.as_str())
                    .push_bind(" AND id = ANY(", Ids(chunk))
                    .push(")");
                for block in crate::blocks::fetch_blocks(scope, sql).await? {
                    found.insert(block.id.clone(), block);
                }
            }
            Ok(found)
        })
        .await
    }
}

//! The front matter of a page as a question of the notes reads it: `page_properties`,
//! with `page_tags` and `page_aliases` that hang on it, made from the page's field
//! `frontmatter` ([`fvoci_model::knowledge::PageFrontmatter`]) with every write of the
//! page, in its transaction ([`refresh`]), and never written otherwise. A page goes to
//! the trash, or its wiki does, and its rows go with it by their keys; it comes back,
//! and they are made again from what it keeps.

use std::collections::BTreeMap;

use fvoci_model::knowledge::{PageFrontmatter, frontmatter_of, name_key, tag_key};
use fvoci_model::{Block, BlockType, ContainerKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::block_derived::{Before, Refreshing};
use crate::container_kinds;
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// The workspace of the wiki `container_id`, which a page of it is in; `None` where it
/// is no wiki (a diary's entries have no front matter, nor anything else here).
pub(crate) async fn wiki_workspace(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Option<String>, StoreError> {
    let mut sql = scope.sql("SELECT workspace_id, kind FROM containers WHERE id = ");
    sql.bind(Id(container_id));
    push_org(scope, &mut sql, "org_id");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let kind = container_kinds::kind_from_text(&row.text(1)?)?;
    (kind == ContainerKind::Wiki).then(|| row.id(0)).transpose()
}

/// The organization's condition of a statement on the tables of front matter, which
/// their wall does not name to the planner (it holds an `OR`): ` AND org_id = …` where
/// the scope reaches one organization, nothing where it reaches them all.
pub(crate) fn push_org(scope: &Scope<'_>, sql: &mut crate::db::Sql, column: &'static str) {
    if let Some(org) = scope.named_org() {
        sql.push(" AND ").push(column).push_bind(" = ", org);
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct StoredProperty {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    value: Value,
}

/// What the rows of a page say of its front matter, as they are compared.
#[derive(Debug, PartialEq)]
struct Held {
    container_id: String,
    aliases: Vec<String>,
    tags: Vec<String>,
    properties: BTreeMap<String, StoredProperty>,
}

impl Held {
    fn of(frontmatter: &PageFrontmatter, container_id: &str) -> Self {
        let mut properties = BTreeMap::new();
        for property in &frontmatter.properties {
            properties.insert(
                name_key(&property.key),
                StoredProperty {
                    key: property.key.clone(),
                    kind: property.kind.as_str().to_owned(),
                    value: property.value.to_json(),
                },
            );
        }
        Self {
            container_id: container_id.to_owned(),
            aliases: frontmatter.aliases.clone(),
            tags: frontmatter.tags.clone(),
            properties,
        }
    }
}

/// Brings the rows of the page's front matter up to the page as it was just written.
/// A page whose front matter is as it was stored before is left as it is; one whose
/// body alone was written is compared with its rows first.
pub(crate) async fn refresh(
    scope: &mut Scope<'_>,
    block: &Block,
    before: Before<'_>,
    _: Refreshing,
) -> Result<(), StoreError> {
    if block.block_type != BlockType::Page {
        return Ok(());
    }
    let frontmatter = frontmatter_of(&block.fields);
    match before {
        Before::Unchanged => return Ok(()),
        Before::Stored(stored)
            if stored.container_id == block.container_id
                && frontmatter_of(&stored.fields) == frontmatter =>
        {
            return Ok(());
        }
        _ => {}
    }
    let wanted = (!frontmatter.is_empty()).then(|| Held::of(&frontmatter, &block.container_id));
    if matches!(before, Before::Unknown | Before::Stored(_))
        && held(scope, &block.id).await? == wanted
    {
        return Ok(());
    }
    // The tags and other names go with the row, by their keys.
    let mut sql = scope.sql("DELETE FROM page_properties WHERE block_id = ");
    sql.bind(Id(&block.id));
    push_org(scope, &mut sql, "org_id");
    scope.execute(sql).await?;
    let Some(wanted) = wanted else {
        return Ok(());
    };
    let Some(workspace_id) = wiki_workspace(scope, &block.container_id).await? else {
        return Ok(());
    };
    put_down(scope, block, &workspace_id, &frontmatter, &wanted).await
}

/// What the rows of the page hold now; `None` where it has none.
async fn held(scope: &mut Scope<'_>, block_id: &str) -> Result<Option<Held>, StoreError> {
    let mut sql = scope.sql(
        "SELECT container_id, aliases, tags, properties FROM page_properties WHERE block_id = ",
    );
    sql.bind(Id(block_id));
    push_org(scope, &mut sql, "org_id");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(Held {
        container_id: row.id(0)?,
        aliases: row.json_as(1, "aliases")?,
        tags: row.json_as(2, "tags")?,
        properties: row.json_as(3, "properties")?,
    }))
}

/// Writes the rows of the page's front matter, which it has none of now.
async fn put_down(
    scope: &mut Scope<'_>,
    block: &Block,
    workspace_id: &str,
    frontmatter: &PageFrontmatter,
    held: &Held,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO page_properties \
         (block_id, workspace_id, container_id, aliases, tags, properties, updated_at) VALUES (",
    );
    sql.bind(Id(&block.id))
        .push_bind(", ", Id(workspace_id))
        .push_bind(", ", Id(&block.container_id))
        .push_bind(", ", Param::jsonb(&held.aliases)?)
        .push_bind(", ", Param::jsonb(&held.tags)?)
        .push_bind(", ", Param::jsonb(&held.properties)?)
        .push_bind(", ", Time(block.updated_at))
        .push(")");
    scope.execute(sql).await?;
    let place = |sql: &mut crate::db::Sql| {
        sql.bind(Id(workspace_id))
            .push_bind(", ", Id(&block.container_id))
            .push_bind(", ", Id(&block.id));
    };
    if !frontmatter.tags.is_empty() {
        let mut sql =
            scope.sql("INSERT INTO page_tags (workspace_id, container_id, block_id, tag) VALUES ");
        for (index, tag) in frontmatter.tags.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" });
            place(&mut sql);
            sql.push_bind(", ", tag_key(tag)).push(")");
        }
        scope.execute(sql).await?;
    }
    if !frontmatter.aliases.is_empty() {
        let mut sql = scope.sql(
            "INSERT INTO page_aliases (workspace_id, container_id, block_id, alias_lower, alias) \
             VALUES ",
        );
        for (index, alias) in frontmatter.aliases.iter().enumerate() {
            sql.push(if index == 0 { "(" } else { ", (" });
            place(&mut sql);
            sql.push_bind(", ", name_key(alias))
                .push_bind(", ", alias.as_str())
                .push(")");
        }
        scope.execute(sql).await?;
    }
    Ok(())
}

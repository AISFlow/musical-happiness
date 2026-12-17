//! The pages of a wiki: making one at its place among the pages of its parent, moving
//! one with the pages below it, and the tree of them all.
//!
//! A page is a block ([`BlockType::Page`]); what keeps it on a wiki and below a page is
//! checked where every block is stored (`page_places`). Where a page may go, how deep
//! and how many the pages are, and the place it takes are decided over the whole tree
//! read under the wiki's lock ([`PageTree`]).

use fvoci_model::knowledge::{PAGE_FRONTMATTER_FIELD, PageFrontmatter};
use fvoci_model::{
    Block, BlockError, BlockType, Body, NewPage, PAGE_ICON_FIELD, PAGE_ORDER_FIELD, PageLimits,
    PageMove, PageNode, PageTree, Place, new_id, sort_pages,
};
use serde_json::Value;

use crate::db::{Id, Scope, Sql, Time};
use crate::{Store, StoreError, blocks, comment_places, containers, page_places};

pub(crate) mod front_matter;
pub(crate) mod notes;
pub(crate) mod title_links;

/// What a write of a tree (of a wiki's pages, of a course's chapters and units) stored:
/// the block it was about, the siblings whose orders were made anew to leave it room,
/// and what came with it below it (of a copy, or of a page or a chapter back from the
/// trash).
#[derive(Debug, Clone, PartialEq)]
#[must_use = "a write of a tree is told to whoever reads the tree"]
pub struct Written {
    /// The block made, moved, copied or brought back, as it is stored.
    pub first: Block,
    /// The siblings numbered anew, as they are stored, in the order they are listed in.
    pub renumbered: Vec<Block>,
    /// What came with it below it, as it is stored: a parent before what is below it,
    /// and a comment after the block it is on.
    pub below: Vec<Block>,
}

impl Written {
    /// What was written about `first` alone, with the siblings numbered anew for it.
    pub(crate) fn of(first: Block, renumbered: Vec<Block>) -> Self {
        Self {
            first,
            renumbered,
            below: Vec::new(),
        }
    }

    /// The blocks written, in the order a reader of the tree takes them in: the
    /// siblings numbered anew first, which leave the block its place, then the block,
    /// then what is below it.
    pub fn into_blocks(self) -> impl Iterator<Item = Block> {
        let Self {
            first,
            renumbered,
            below,
        } = self;
        renumbered
            .into_iter()
            .chain(std::iter::once(first))
            .chain(below)
    }
}

impl Store {
    /// Makes a page of the wiki as `new` says, at the place it asks for among the pages
    /// of its parent, and returns it with the siblings numbered anew for it. The wiki is
    /// held while the place is worked out, so two pages made at once get two places.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such wiki, and
    /// [`StoreError::InvalidBlock`] if the board is no wiki, the parent is no page of
    /// it, the page would be deeper or the wiki larger than `limits` let them, the page
    /// to go after is no page of the same parent, or the title or the icon may not be
    /// stored.
    pub async fn create_page(
        &self,
        wiki_id: &str,
        new: &NewPage,
        limits: PageLimits,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.create_page_with_body(wiki_id, new, None, limits, user_id)
            .await
    }

    /// Makes a page of the wiki as `new` says, with an optional initial validated [`Body`],
    /// atomically in one transaction.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Store::create_page`].
    pub async fn create_page_with_body(
        &self,
        wiki_id: &str,
        new: &NewPage,
        body: Option<Body>,
        limits: PageLimits,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.create_page_with_content(wiki_id, new, body, None, limits, user_id)
            .await
    }

    /// Makes a page of the wiki as `new` says, with an optional initial validated [`Body`]
    /// and normalized [`PageFrontmatter`], atomically in one transaction.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Store::create_page`].
    pub async fn create_page_with_content(
        &self,
        wiki_id: &str,
        new: &NewPage,
        body: Option<Body>,
        frontmatter: Option<&PageFrontmatter>,
        limits: PageLimits,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        self.transaction(async |scope| {
            let Some(kind) = containers::lock_container_of_kind(scope, wiki_id).await? else {
                return Err(StoreError::not_found(format_args!("board ID={wiki_id}")));
            };
            make_page_with_frontmatter(
                scope,
                wiki_id,
                kind,
                new,
                body.clone(),
                frontmatter,
                limits,
                user_id,
            )
            .await
        })
        .await
    }

    /// Moves a page of the wiki, with every page below it, below the parent `to` says
    /// (a page of the same wiki, or the top) at the place it asks for, and returns it
    /// with the siblings numbered anew for it. The wiki is held from before the tree is
    /// read, so of two moves at once the second is decided on what the first left.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the wiki has no such page, and
    /// [`StoreError::InvalidBlock`] if the parent is no page of the wiki, is the page
    /// itself or a page below it, or would leave a page deeper than `limits` let it be,
    /// or if the page to go after is no other page of that parent.
    pub async fn move_page(
        &self,
        wiki_id: &str,
        page_id: &str,
        to: &PageMove,
        limits: PageLimits,
        user_id: &str,
    ) -> Result<Written, StoreError> {
        let (written, _) = self
            .move_page_with_options(wiki_id, page_id, Some(to), None, None, limits, user_id)
            .await?;
        Ok(written)
    }

    /// Atomically moves (when `to` is `Some`), optionally renames, and optionally trashes
    /// an overwritten destination page in one PostgreSQL transaction under the wiki's lock.
    /// When `to` is `None`, keeps the page's current parent and sibling order untouched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the wiki or source/replaced page is absent,
    /// or [`StoreError::InvalidBlock`] if the move, title, or overwrite violates invariants.
    #[expect(
        clippy::too_many_arguments,
        reason = "single-tx move/rename/replace options"
    )]
    pub async fn move_page_with_options(
        &self,
        wiki_id: &str,
        page_id: &str,
        to: Option<&PageMove>,
        new_title: Option<&str>,
        replace_page_id: Option<&str>,
        limits: PageLimits,
        user_id: &str,
    ) -> Result<(Written, Vec<Block>), StoreError> {
        self.transaction(async |scope| {
            let not_found = || StoreError::not_found(format_args!("page ID={page_id}"));
            containers::lock_container_of_kind(scope, wiki_id)
                .await?
                .ok_or_else(not_found)?;
            let mut page = blocks::find_block(scope, page_id)
                .await?
                .filter(|b| b.container_id == wiki_id && b.block_type == BlockType::Page)
                .ok_or_else(not_found)?;
            let invalid = |source| StoreError::InvalidBlock {
                id: page_id.to_owned(),
                source,
            };
            let title_changed = match new_title {
                Some(t) if t != page.title => {
                    t.clone_into(&mut page.title);
                    page.validate().map_err(invalid)?;
                    true
                }
                _ => false,
            };
            let mut tree = page_tree(scope, wiki_id).await?;
            if let Some(target) = to {
                tree.check_move(page_id, &target.parent_id, limits)
                    .map_err(invalid)?;
            }
            let mut trashed = Vec::new();
            if let Some(dst_id) = replace_page_id
                && dst_id != page_id
            {
                if !tree.contains(dst_id) {
                    return Err(StoreError::not_found(format_args!("page ID={dst_id}")));
                }
                let target_parent = to.map_or(page.parent_id.as_str(), |m| m.parent_id.as_str());
                let doomed_ids = tree.below(dst_id);
                if doomed_ids.contains(&page_id)
                    || (!target_parent.is_empty() && doomed_ids.contains(&target_parent))
                {
                    return Err(invalid(BlockError::ParentBelowBlock));
                }
                trashed = crate::trash::delete_block(scope, dst_id, user_id).await?;
                tree = page_tree(scope, wiki_id).await?;
            }
            let same_place = match to {
                None => true,
                Some(target) => {
                    page.parent_id == target.parent_id
                        && tree
                            .is_at(page_id, &target.parent_id, target.after.as_deref())
                            .map_err(invalid)?
                }
            };
            if same_place && !title_changed {
                return Ok((Written::of(page, Vec::new()), trashed));
            }
            let renumbered = match to {
                Some(target) if !same_place => {
                    let place = tree
                        .place(&target.parent_id, target.after.as_deref(), page_id)
                        .map_err(invalid)?;
                    page.parent_id.clone_from(&target.parent_id);
                    write_place(scope, &mut page, place).await?
                }
                _ => Vec::new(),
            };
            blocks::insert_block(scope, &mut page, user_id).await?;
            Ok((Written::of(page, renumbered), trashed))
        })
        .await
    }

    /// The pages of the wiki without their bodies, in the order of
    /// [`fvoci_model::sort_pages`]: each names its parent, which is how they are a
    /// tree. A board that is no wiki has none.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn get_page_tree(&self, wiki_id: &str) -> Result<Vec<PageNode>, StoreError> {
        self.with_conn(async |scope| {
            let mut pages = page_nodes(scope, wiki_id).await?;
            sort_pages(&mut pages);
            Ok(pages)
        })
        .await
    }
}

/// Makes a page of the wiki, which the caller holds and found of `kind`, as `new` says,
/// with an optional body: at the place it asks for among the pages of its parent, held
/// to `limits`. Returns it with the siblings numbered anew for it.
pub(crate) async fn make_page(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    kind: fvoci_model::ContainerKind,
    new: &NewPage,
    body: Option<Body>,
    limits: PageLimits,
    user_id: &str,
) -> Result<Written, StoreError> {
    make_page_with_frontmatter(scope, wiki_id, kind, new, body, None, limits, user_id).await
}

#[expect(clippy::too_many_arguments, reason = "internal page constructor")]
async fn make_page_with_frontmatter(
    scope: &mut Scope<'_>,
    wiki_id: &str,
    kind: fvoci_model::ContainerKind,
    new: &NewPage,
    body: Option<Body>,
    frontmatter: Option<&PageFrontmatter>,
    limits: PageLimits,
    user_id: &str,
) -> Result<Written, StoreError> {
    let mut page = Block {
        id: new_id(),
        container_id: wiki_id.to_owned(),
        block_type: BlockType::Page,
        title: new.title.clone(),
        body,
        ..Block::default()
    };
    page.parent_id.clone_from(&new.parent_id);
    if !new.icon.is_empty() {
        page.fields
            .insert(PAGE_ICON_FIELD.to_owned(), Value::from(new.icon.clone()));
    }
    if let Some(field) = frontmatter.and_then(PageFrontmatter::to_field) {
        page.fields
            .insert(PAGE_FRONTMATTER_FIELD.to_owned(), field.0);
    }
    // What the page says of itself and where it goes below are refused before its place
    // among its siblings is: of a request that is wrong in both, the parent is named,
    // whose pages the place was to be among.
    let invalid = |source| StoreError::InvalidBlock {
        id: page.id.clone(),
        source,
    };
    page.validate().map_err(invalid)?;
    let parent_type = if page.parent_id.is_empty() {
        None
    } else {
        let found = comment_places::type_on_container(scope, &page.parent_id, wiki_id).await?;
        Some(found.ok_or_else(|| invalid(BlockError::ParentNotOnContainer))?)
    };
    page_places::check(&page, kind, parent_type.as_ref())?;
    let tree = page_tree(scope, wiki_id).await?;
    tree.check_room(&page.parent_id, 1, 1, limits)
        .map_err(invalid)?;
    let place = tree
        .place(&page.parent_id, new.after.as_deref(), "")
        .map_err(invalid)?;
    let renumbered = write_place(scope, &mut page, place).await?;
    blocks::insert_block(scope, &mut page, user_id).await?;
    Ok(Written::of(page, renumbered))
}

/// The pages of the wiki without their bodies, in no order.
pub(crate) async fn page_nodes(
    scope: &mut Scope<'_>,
    wiki_id: &str,
) -> Result<Vec<PageNode>, StoreError> {
    let mut sql = scope.sql(
        "SELECT id, parent_id, title, fields - 'frontmatter', created_at, updated_at \
         FROM blocks WHERE container_id = ",
    );
    sql.bind(Id(wiki_id))
        .push_bind(" AND type = ", BlockType::Page.as_str());
    let rows = scope.fetch_all(sql).await?;
    let mut pages = Vec::with_capacity(rows.len());
    for row in &rows {
        pages.push(PageNode::from(Block {
            id: row.id(0)?,
            parent_id: row.id(1)?,
            block_type: BlockType::Page,
            title: row.text(2)?,
            fields: row.json_map(3, "fields")?,
            created_at: row.time(4)?,
            updated_at: row.time(5)?,
            ..Block::default()
        }));
    }
    Ok(pages)
}

/// The tree of the wiki's pages, which the wiki is held for: what its decisions need of
/// each, and no title or body.
pub(crate) async fn page_tree(
    scope: &mut Scope<'_>,
    wiki_id: &str,
) -> Result<PageTree, StoreError> {
    let mut sql =
        scope.sql("SELECT id, parent_id, fields - 'frontmatter' FROM blocks WHERE container_id = ");
    sql.bind(Id(wiki_id))
        .push_bind(" AND type = ", BlockType::Page.as_str());
    let mut nodes = Vec::new();
    for row in &scope.fetch_all(sql).await? {
        nodes.push(PageNode::from(Block {
            id: row.id(0)?,
            parent_id: row.id(1)?,
            block_type: BlockType::Page,
            fields: row.json_map(2, "fields")?,
            ..Block::default()
        }));
    }
    Ok(nodes.into_iter().collect())
}

/// Gives `page` the order of `place`, and stores the orders of the siblings it numbers
/// anew. Returns those siblings as stored.
pub(crate) async fn write_place(
    scope: &mut Scope<'_>,
    page: &mut Block,
    place: Place,
) -> Result<Vec<Block>, StoreError> {
    page.fields
        .insert(PAGE_ORDER_FIELD.to_owned(), Value::from(place.order));
    let mut renumbered = Vec::with_capacity(place.renumbered.len());
    for (sibling_id, order) in place.renumbered {
        renumbered.push(write_order(scope, &sibling_id, order).await?);
    }
    Ok(renumbered)
}

/// Columns read and returned by [`write_order`], without the potentially multi-megabyte
/// `body` column.
const ORDER_READ_COLUMNS: &str = "id, parent_id, created_by, modified_by, type, title, fields, \
                                  created_at, updated_at, container_id, number";

/// The start of the statement that gives blocks the order `order` (`fields.order`) and
/// moves their `updatedAt` on, past what it was and to now at least: the caller says
/// which blocks, and what comes back.
pub(crate) fn set_order(scope: &Scope<'_>, order: String) -> Sql {
    let set = scope.json_text_set("fields", PAGE_ORDER_FIELD);
    let mut sql = scope.sql("UPDATE blocks SET fields = ");
    sql.push(&set.open)
        .bind(order)
        .push(&set.close)
        .push(", updated_at = ")
        .push(&scope.greatest_open())
        .bind(Time(scope.now_millis()))
        .push(", ")
        .push(&scope.a_millisecond_after("updated_at"))
        .push(")");
    sql
}

/// Stores a new order of a page and nothing else of it: who changed it last stays, and
/// nothing that follows from a block (its files, what a search holds of it) reads its
/// order. Its `updatedAt` moves on, so that whoever holds it takes the change. Updates
/// `fields.order` in SQL ([`set_order`]) and returns the page without loading its
/// `body`.
async fn write_order(
    scope: &mut Scope<'_>,
    page_id: &str,
    order: String,
) -> Result<Block, StoreError> {
    let mut sql = set_order(scope, order);
    sql.push_bind(" WHERE id = ", Id(page_id))
        .push([" RETURNING ", ORDER_READ_COLUMNS]);
    let row = scope
        .fetch_optional(sql)
        .await?
        .ok_or_else(|| StoreError::not_found(format_args!("page ID={page_id}")))?;
    Ok(Block {
        id: row.id(0)?,
        parent_id: row.id(1)?,
        created_by: row.id(2)?,
        modified_by: row.id(3)?,
        block_type: blocks::block_type_column(&row, 4, "type")?,
        title: row.text(5)?,
        fields: row.json_map(6, "fields")?,
        created_at: row.time(7)?,
        updated_at: row.time(8)?,
        deleted_at: None,
        container_id: row.id(9)?,
        number: crate::card_numbers::number_from_row(&row, 10)?,
        body: None,
        edited_at: 0,
    })
}

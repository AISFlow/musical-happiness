//! What a wiki knows of its notes besides their titles and bodies: the front matter of
//! a page (`getPageProperties`, `putPageProperties`), the page a link by title waits for
//! (`createPageFromStub`), and the pages a declarative question finds (`queryNotes`).
//! The mentions of a note that no link names are [`mentions`].
//!
//! A diary is none of this: its entries are no pages, and no question looks in it.

mod canvas;
mod mentions;

use std::collections::HashMap;

use fvoci_model::knowledge::{
    NoteQuery, NoteQueryRow, NoteRefusal, NotesFound, PAGE_FRONTMATTER_FIELD, PageFrontmatter,
    StubPage, StubPageMade, frontmatter_of, link_titled,
};
use fvoci_model::{
    Block, BlockPatch, BodyChange, Container, ContainerKind, NewPage, PAGE_ICON_FIELD, Page,
    Refusal, Refusals,
};
use fvoci_store::{ByAgent, StubOutcome};

use super::blocks::{ChangeAction, ChangeNotification, log_notification};
use super::changes::Changes;
use super::{App, Reached};
use crate::error::{AppError, ErrorKind, Reason};
use crate::permissions::ContainerPermission;

pub use canvas::{EXPORT_CANVAS_DENIED, IMPORT_CANVAS_DENIED};
pub use mentions::LINK_MENTION_DENIED;

/// What a member of the wiki who may not edit it is refused changing a page's front
/// matter with.
pub const PUT_PROPERTIES_DENIED: &str = "access denied to change the properties of the page";

/// The most pages a link by title is made a reference in when its page is made.
const STUB_SOURCES_LINKED_MAX: usize = 50;

/// A refusal of front matter, a canvas or a question, as the request's error: a 400
/// whose entry of `errors` names the member and the reason.
pub(crate) fn refused(refusal: NoteRefusal) -> AppError {
    AppError::from(Refusals::from(Refusal::from(refusal)))
}

impl App {
    /// Changes the front matter of the page of the wiki `on` reached to `written`, for
    /// an editor of it: kept as [`PageFrontmatter::normalized`] makes it, among the
    /// page's fields, with what a question of the notes reads of it, in one write of the
    /// page, of which its wiki's members are told as of any.
    ///
    /// # Errors
    ///
    /// Returns [`PUT_PROPERTIES_DENIED`] as [`Reached::require`] does, a not-found error
    /// for a block that is no page of the wiki, 400 at the member refused, and what
    /// writing the page returns.
    pub async fn put_page_frontmatter(
        &self,
        on: &Reached,
        page: &Block,
        written: PageFrontmatter,
        agent: Option<ByAgent<'_>>,
    ) -> Result<PageFrontmatter, AppError> {
        on.require(ContainerPermission::ManageCards, PUT_PROPERTIES_DENIED)?;
        if !on.holds(page) {
            return Err(AppError::not_found("page"));
        }
        let frontmatter = written.normalize_checked().map_err(refused)?;
        if frontmatter == frontmatter_of(&page.fields) {
            return Ok(frontmatter);
        }
        let mut patch = BlockPatch::default();
        match frontmatter.to_field() {
            Some(field) => {
                patch
                    .updated_fields
                    .insert(PAGE_FRONTMATTER_FIELD.to_owned(), field);
            }
            None => patch.deleted_fields.push(PAGE_FRONTMATTER_FIELD.to_owned()),
        }
        let patched = self
            .patch_block_as(
                &page.id,
                &patch,
                on.user_id(),
                ChangeNotification::Send,
                agent,
            )
            .await?;
        Ok(frontmatter_of(&patched.fields))
    }

    /// The page of the wiki `on` reached that `stub.title` names, for an editor of it:
    /// the one called so already (by its title or another name, whatever the case), or
    /// one made so, below `stub.parentId` and last there. A page made takes the place of
    /// the links by its title in the wiki's pages, which become references to it: those
    /// of up to 50 pages, the others staying links by title, which now name it.
    ///
    /// # Errors
    ///
    /// The errors of [`App::create_page`].
    pub async fn page_from_stub(
        &self,
        on: &Reached,
        stub: StubPage,
        agent: Option<ByAgent<'_>>,
    ) -> Result<StubPageMade, AppError> {
        let wiki = on.require(
            ContainerPermission::ManageCards,
            super::pages::CREATE_PAGE_DENIED,
        )?;
        let new = NewPage {
            title: stub.title.trim().to_owned(),
            parent_id: stub.parent_id,
            ..NewPage::default()
        };
        if new.title.is_empty() {
            return Err(
                AppError::bad_request("a page made for a link has its title")
                    .with_pointer("/title"),
            );
        }
        new.check_request()?;
        self.write_container_bodies(&wiki.id).await?;
        let limits = self.limits().pages;
        let outcome = {
            let _structure = self.collab().changing_structure(self, &wiki.id).await;
            self.store()
                .page_for_stub(&wiki.id, &new, limits, on.user_id())
                .await?
        };
        let (page, created, sources) = match outcome {
            StubOutcome::Found { page, sources } => (page, false, sources),
            StubOutcome::Made { written, sources } => {
                log_notification(
                    ChangeNotification::Send,
                    ChangeAction::Add,
                    &written.first.id,
                );
                let page = written.first.clone();
                self.tell(Changes::in_workspace(&wiki.workspace_id).changed(written.into_blocks()));
                (page, true, sources)
            }
        };
        let mut linked = 0;
        let to_link: Vec<&str> = sources
            .iter()
            .take(STUB_SOURCES_LINKED_MAX)
            .map(String::as_str)
            .collect();
        let mut preloaded = if to_link.is_empty() {
            HashMap::new()
        } else {
            self.store().pages_of_wiki(&wiki.id, &to_link).await?
        };
        for source_id in to_link {
            let initial = preloaded.remove(source_id);
            if self
                .link_title_in(
                    on.user_id(),
                    wiki,
                    source_id,
                    initial,
                    (&new.title, &page.id),
                    agent,
                )
                .await?
            {
                linked += 1;
            }
        }
        Ok(StubPageMade {
            page: Page::from(page),
            created,
            resolved_stubs: u32::try_from(sources.len()).unwrap_or(u32::MAX),
            linked_sources: linked,
        })
    }

    /// Makes the links by `title` of the page `source_id` of `wiki` references to
    /// `target_id`, as `user_id` writes; whether it did. Attempt 1 reuses the batch-read
    /// `initial` page (and known `wiki.workspace_id`) to avoid per-page re-reads; only a
    /// concurrent `Conflict` triggers a single fresh reload via [`App::page_of`]. A page
    /// gone, one with active human editors when an agent writes, or one changed twice
    /// while it was read, keeps its links by title, which name the page.
    async fn link_title_in(
        &self,
        user_id: &str,
        wiki: &Container,
        source_id: &str,
        mut initial: Option<Block>,
        (title, target_id): (&str, &str),
        agent: Option<ByAgent<'_>>,
    ) -> Result<bool, AppError> {
        for attempt in 0..2 {
            let source = if attempt == 0 {
                let Some(page) = initial.take() else {
                    return Ok(false);
                };
                page
            } else {
                let Ok(page) = self.page_of(&wiki.id, source_id).await else {
                    return Ok(false);
                };
                page
            };
            let Some(body) = source
                .body
                .as_ref()
                .and_then(|body| link_titled(body, title, target_id))
            else {
                return Ok(false);
            };
            let patch = BlockPatch {
                body: BodyChange::Set(body),
                read_at: Some(source.updated_at),
                ..BlockPatch::default()
            };
            match self
                .patch_loaded_block_as(
                    source,
                    &wiki.workspace_id,
                    &patch,
                    user_id,
                    ChangeNotification::Send,
                    agent,
                )
                .await
            {
                Ok(_) => return Ok(true),
                Err(error) if error.reason() == Some(Reason::RoomHasActiveEditors) => {
                    tracing::info!(
                        source_id,
                        target_id,
                        "a link by title stayed text: editors are active in its page"
                    );
                    return Ok(false);
                }
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
                Err(error) if error.kind() == ErrorKind::Conflict => {}
                Err(error) => return Err(error),
            }
        }
        tracing::info!(
            source_id,
            target_id,
            "a link by title stayed text: its page kept changing"
        );
        Ok(false)
    }

    /// The pages of the wikis of the workspace the user reads that `query` finds, in its
    /// order, each with its wiki's title and its front matter; and whether there were
    /// more than its limit. A wiki the question names that the user does not read is
    /// looked in as one that is not there: not at all.
    ///
    /// # Errors
    ///
    /// Returns 400 at the member of the question refused, and the store's error if a
    /// read fails.
    pub async fn query_notes(
        &self,
        user_id: &str,
        workspace_id: &str,
        query: NoteQuery,
    ) -> Result<NotesFound, AppError> {
        let query = query.checked().map_err(refused)?;
        let containers = self.containers_held(user_id, workspace_id).await?;
        let read = self.containers_read(user_id, containers).await?;
        let wikis: Vec<&str> = read
            .values()
            .filter(|container| container.kind == ContainerKind::Wiki)
            .filter(|container| {
                query.container_ids.is_empty() || query.container_ids.contains(&container.id)
            })
            .map(|container| container.id.as_str())
            .collect();
        let (pages, truncated) = self
            .store()
            .query_notes(workspace_id, &wikis, &query)
            .await?;
        let notes = pages
            .into_iter()
            .filter_map(|page| {
                let wiki = read.get(&page.container_id)?;
                let frontmatter = frontmatter_of(&page.fields);
                let icon = page
                    .fields
                    .get(PAGE_ICON_FIELD)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                Some(NoteQueryRow {
                    id: page.id,
                    title: page.title,
                    icon,
                    container_id: page.container_id,
                    container_title: wiki.title.clone(),
                    created_at: page.created_at,
                    updated_at: page.updated_at,
                    aliases: frontmatter.aliases,
                    tags: frontmatter.tags,
                    properties: frontmatter.properties,
                })
            })
            .collect();
        Ok(NotesFound { notes, truncated })
    }
}

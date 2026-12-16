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

/// Maximum source pages preloaded together when rewriting `[[title]]` stubs, keeping
/// peak in-memory body buffers bounded (`4 * 6 MiB <= 24 MiB`) while still amortizing
/// database pool checkouts across batches.
const STUB_PRELOAD_BATCH: usize = 4;

/// Slices candidate stub source IDs into bounded preload batches, capping total rewritten
/// sources at [`STUB_SOURCES_LINKED_MAX`] and each batch at [`STUB_PRELOAD_BATCH`].
fn stub_preload_batches(sources: &[String]) -> impl Iterator<Item = &[String]> {
    let capped = &sources[..sources.len().min(STUB_SOURCES_LINKED_MAX)];
    capped.chunks(STUB_PRELOAD_BATCH)
}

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
                    .insert(PAGE_FRONTMATTER_FIELD.to_owned(), field.0);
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
        let linked = self
            .link_stub_sources(on.user_id(), wiki, &sources, (&new.title, &page.id), agent)
            .await;
        Ok(StubPageMade {
            page: Page::from(page),
            created,
            resolved_stubs: u32::try_from(sources.len()).unwrap_or(u32::MAX),
            linked_sources: linked,
        })
    }

    /// Rewrites `[[title]]` links in up to [`STUB_SOURCES_LINKED_MAX`] candidate source
    /// pages in bounded batches of [`STUB_PRELOAD_BATCH`], releasing each batch's page
    /// bodies before fetching the next. Because the target page is already committed,
    /// batch-read and per-source errors are logged and skipped rather than failing the
    /// response.
    async fn link_stub_sources(
        &self,
        user_id: &str,
        wiki: &Container,
        sources: &[String],
        (title, target_id): (&str, &str),
        agent: Option<ByAgent<'_>>,
    ) -> u32 {
        let mut linked = 0;
        let mut chunk_ids = Vec::with_capacity(STUB_PRELOAD_BATCH);
        for chunk in stub_preload_batches(sources) {
            chunk_ids.clear();
            chunk_ids.extend(chunk.iter().map(String::as_str));
            let mut preloaded = match self.store().pages_of_wiki(&wiki.id, &chunk_ids).await {
                Ok(pages) => pages,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        wiki_id = %wiki.id,
                        batch_len = chunk_ids.len(),
                        "batch preload of stub sources failed; falling back to per-source reads"
                    );
                    HashMap::new()
                }
            };
            for &source_id in &chunk_ids {
                let initial = preloaded.remove(source_id);
                match self
                    .link_title_in(user_id, wiki, source_id, initial, (title, target_id), agent)
                    .await
                {
                    Ok(true) => linked += 1,
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            source_id,
                            target_id,
                            "a link by title stayed text: rewriting source page failed after target page committed"
                        );
                    }
                }
            }
        }
        linked
    }

    /// Exposes [`Self::link_title_in`] to integration tests for exercising stale-preload
    /// conflict retry, stale-empty recheck, and batch-preload fallback paths directly.
    ///
    /// # Errors
    ///
    /// Propagates unexpected write errors from `patch_loaded_block_as`.
    #[cfg(any(test, feature = "test-util"))]
    pub async fn link_title_in_with_preload(
        &self,
        user_id: &str,
        wiki: &Container,
        source_id: &str,
        initial: Option<Block>,
        (title, target_id): (&str, &str),
        agent: Option<ByAgent<'_>>,
    ) -> Result<bool, AppError> {
        self.link_title_in(user_id, wiki, source_id, initial, (title, target_id), agent)
            .await
    }

    /// Makes the links by `title` of the page `source_id` of `wiki` references to
    /// `target_id`, as `user_id` writes; whether it did. Reuses the batch-read `initial`
    /// page when present to avoid per-page re-reads; a stale-empty preload (missing from
    /// the batch or lacking a matching link) triggers one fresh [`App::page_of`] check
    /// before skipping, and a concurrent `Conflict` reloads once via [`App::page_of`].
    /// A page gone, an unreadable source page, one with active human editors when an
    /// agent writes, or one changed twice while it was read keeps its links by title.
    async fn link_title_in(
        &self,
        user_id: &str,
        wiki: &Container,
        source_id: &str,
        mut initial: Option<Block>,
        (title, target_id): (&str, &str),
        agent: Option<ByAgent<'_>>,
    ) -> Result<bool, AppError> {
        let mut attempts = 0;
        while attempts < 2 {
            let (source, from_preload) = match initial.take() {
                Some(page) => (page, true),
                None => match self.page_of(&wiki.id, source_id).await {
                    Ok(page) => (page, false),
                    Err(error) => {
                        if error.kind() != ErrorKind::NotFound {
                            tracing::warn!(
                                %error,
                                source_id,
                                target_id,
                                "a link by title stayed text: failed to load source page"
                            );
                        }
                        return Ok(false);
                    }
                },
            };
            let Some(body) = source
                .body
                .as_ref()
                .and_then(|body| link_titled(body, title, target_id))
            else {
                if from_preload {
                    // Preloaded snapshot lacked the link; do one fresh read before skipping.
                    continue;
                }
                return Ok(false);
            };
            attempts += 1;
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

#[cfg(test)]
mod tests {
    use super::{STUB_PRELOAD_BATCH, STUB_SOURCES_LINKED_MAX, stub_preload_batches};

    #[test]
    fn stub_preload_batches_bound_batch_size_and_total_sources() {
        assert!(
            (1..=4).contains(&STUB_PRELOAD_BATCH),
            "STUB_PRELOAD_BATCH must stay <= 4 to cap peak body buffers at <= 24 MiB"
        );

        let fifteen: Vec<String> = (0..15).map(|i| format!("src-{i}")).collect();
        let batches_15: Vec<usize> = stub_preload_batches(&fifteen)
            .map(<[String]>::len)
            .collect();
        assert!(
            batches_15.len() >= 4,
            "15 stub sources must span >= 4 bounded batches, got {batches_15:?}"
        );
        assert!(
            batches_15.iter().all(|&len| (1..=4).contains(&len)),
            "every preload batch must stay within 1..=4, got {batches_15:?}"
        );
        assert_eq!(batches_15.iter().sum::<usize>(), 15);

        let sixty: Vec<String> = (0..60).map(|i| format!("src-{i}")).collect();
        let batches_60: Vec<usize> = stub_preload_batches(&sixty).map(<[String]>::len).collect();
        assert_eq!(
            batches_60.iter().sum::<usize>(),
            STUB_SOURCES_LINKED_MAX,
            "total preloaded sources must cap at STUB_SOURCES_LINKED_MAX"
        );
        assert!(
            batches_60.len() >= 13 && batches_60.iter().all(|&len| (1..=4).contains(&len)),
            "50 stub sources must split into >= 13 bounded batches (<= 4), got {batches_60:?}"
        );
    }
}

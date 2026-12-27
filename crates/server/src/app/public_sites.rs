//! Publishing a board or a wiki as a site (`/s/{slug}`), and reading one as anybody
//! does: its shell, one page or card of it, and a search of it.
//!
//! A site opens from its address alone, looked up anew for every request
//! ([`fvoci_store::Store::open_public_site`]): taken down, or of an organization that
//! turned its public links off, it is gone from the next request. What it answers names
//! nobody, as a public link's reads do: who made or changed a page or a card, the people
//! of a card and of a view's filter, and the mentions of a body are emptied, and a
//! reference keeps its identifier only for a page or a card of the site.

use std::collections::HashSet;
use std::net::IpAddr;
use std::num::NonZeroU32;

use fvoci_model::{
    Block, BlockType, Body, ContainerKind, ContainerKinds, Page, PersonProperties, PublicSite,
    PublicSiteHit, PublicSiteShell,
};
use fvoci_store::public_sites::SiteSearch;
use fvoci_store::{StoreError, Taken};

use super::{App, CardPreviews, ListPage};
use crate::error::{AppError, OrMissing as _, Reason};
use crate::search;

/// The most characters a search of a site asks for.
pub const SITE_SEARCH_MAX_CHARS: usize = 200;

/// The most words of a search of a site; the rest are not looked for.
const SEARCH_MAX_WORDS: usize = 8;

/// The most hits a search of a site answers with.
pub const SITE_SEARCH_MAX_HITS: i64 = 30;

/// A site as its address opens it ([`App::enter_public_site`]).
#[derive(Debug, Clone)]
pub struct OpenedSite {
    /// The application behind the wall of the site's organization, reaching boards and
    /// wikis alone.
    pub app: App,
    /// Whether the site is a board's or a wiki's.
    pub kind: ContainerKind,
    /// The site's settings.
    pub site: PublicSite,
}

/// What a site is copied as, and into which workspace ([`App::clone_public_site`]).
#[derive(Debug, Clone, Copy)]
pub struct SiteClone<'a> {
    /// The site's address.
    pub slug: &'a str,
    /// The workspace the copy is made in.
    pub workspace_id: &'a str,
    /// The copy's title; `None` or blank for the site's container's, with `copy`.
    pub title: Option<&'a str>,
    /// The client's address, which an address that opens nothing counts against.
    pub address: Option<IpAddr>,
}

impl App {
    /// The site of a board or a wiki; one never published is not enabled and has no
    /// address.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the site cannot be read.
    pub async fn public_site(&self, container_id: &str) -> Result<PublicSite, AppError> {
        Ok(self
            .store()
            .public_site(container_id)
            .await?
            .unwrap_or_else(|| PublicSite {
                container_id: container_id.to_owned(),
                ..PublicSite::default()
            }))
    }

    /// Publishes a board or a wiki as `site` says, or changes its site, as `user_id` asks,
    /// and returns it as stored. Enabling it is refused while the organization has its
    /// public links off; changing a site that stays off is not.
    ///
    /// # Errors
    ///
    /// Returns 400 for settings that are refused, 403 with the reason
    /// `public_links_off` for a site enabled while the organization's public links are
    /// off, 404 for no such board or wiki, 409 with the reason `slug_taken` for an
    /// address another site has, and the store's error.
    pub async fn put_public_site(
        &self,
        mut site: PublicSite,
        user_id: &str,
    ) -> Result<PublicSite, AppError> {
        site.validate()?;
        if site.enabled && !self.public_links_on().await? {
            return Err(
                AppError::forbidden("the organization has turned its public links off")
                    .with_reason(Reason::PublicLinksOff),
            );
        }
        match self.store().put_public_site(&site, user_id).await {
            Ok(stored) => Ok(stored),
            Err(StoreError::Conflict(Taken::SiteSlug)) => {
                Err(AppError::conflict("another site has the address")
                    .with_reason(Reason::SlugTaken)
                    .with_field("slug"))
            }
            Err(error) => Err(error).or_missing("board"),
        }
    }

    /// Takes the site of a board or a wiki down and forgets its address, which another
    /// site may take then. A container without a site is left as it is.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the site cannot be deleted.
    pub async fn delete_public_site(&self, container_id: &str) -> Result<(), AppError> {
        self.store().delete_public_site(container_id).await?;
        Ok(())
    }

    /// The site whose address is `slug`, while anybody reads it; `None` for any other
    /// address, and for every address while the server is configured without public
    /// links.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the address cannot be looked up: that is no "no".
    pub async fn enter_public_site(&self, slug: &str) -> Result<Option<OpenedSite>, AppError> {
        // An address no site may have is looked up nowhere: no NUL reaches the database.
        if !self.config().allow_public_links || !PublicSite::is_address(slug) {
            return Ok(None);
        }
        let Some(open) = self.store().open_public_site(slug).await? else {
            return Ok(None);
        };
        Ok(Some(OpenedSite {
            app: self
                .in_organization(&open.org_id)?
                .reaching(ContainerKinds::PUBLISHED),
            kind: open.kind,
            site: open.site,
        }))
    }
}

impl OpenedSite {
    /// The board or the wiki of the site.
    pub fn container_id(&self) -> &str {
        &self.site.container_id
    }

    /// The site's title: its own, or else its container's.
    ///
    /// # Errors
    ///
    /// Returns 404 for a container that went meanwhile, and the store's error.
    pub async fn title(&self) -> Result<String, AppError> {
        if self.site.site_title.is_empty() {
            return Ok(self.app.container(self.container_id()).await?.title);
        }
        Ok(self.site.site_title.clone())
    }

    fn title_or(&self, container_title: &str) -> String {
        if self.site.site_title.is_empty() {
            container_title.to_owned()
        } else {
            self.site.site_title.clone()
        }
    }

    /// Whether a signed-in reader may copy the site: the site lets them, and its
    /// organization lets what is in it be copied out.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the organization cannot be read.
    pub async fn clone_allowed(&self) -> Result<bool, AppError> {
        Ok(self.site.allow_template_clone && self.app.organization().await?.allow_copy_out)
    }

    /// The site as anybody reads it: its words, and a wiki's tree of pages or a board's
    /// properties, views and first cards, naming nobody.
    ///
    /// # Errors
    ///
    /// Returns 404 for a container that went meanwhile, and the store's error.
    pub async fn shell(&self) -> Result<PublicSiteShell, AppError> {
        let app = &self.app;
        let id = self.container_id();
        let mut container = app.container(id).await?;
        let mut shell = PublicSiteShell {
            slug: self.site.slug.clone(),
            site_title: self.title_or(&container.title),
            site_description: self.site.site_description.clone(),
            container_kind: self.kind,
            icon: container.icon.clone(),
            allow_search: self.site.allow_search,
            allow_template_clone: self.clone_allowed().await?,
            allow_indexing: self.site.allow_indexing,
            updated_at: container.updated_at.max(self.site.updated_at),
            ..PublicSiteShell::default()
        };
        if self.kind == ContainerKind::Wiki {
            shell.pages = app.page_tree(id).await?;
        } else {
            let mut views = app.blocks(id, None, Some(&BlockType::View)).await?;
            let more = PublicSiteShell::CARDS_MAX + 1;
            let page = ListPage {
                page: 0,
                per_page: NonZeroU32::new(u32::try_from(more).unwrap_or(u32::MAX))
                    .unwrap_or(NonZeroU32::MIN),
            };
            let mut cards = app.cards_for_board(id, page, CardPreviews::With).await?;
            // Whether more were there is told by what was read, templates among it.
            shell.cards_complete = cards.len() <= PublicSiteShell::CARDS_MAX;
            // A card template is no card of the site.
            cards.retain(|card| !card.is_template);
            cards.truncate(PublicSiteShell::CARDS_MAX);
            for people in self.people_since(container.person_properties()).await? {
                for view in &mut views {
                    view.hide_people(&people);
                }
                for card in &mut cards {
                    card.hide_people(&people);
                }
            }
            for view in &mut views {
                // No page and no paper is on the site of a board.
                view.clear_references_but(&HashSet::new());
            }
            shell.views = views.into_iter().map(fvoci_model::Block::outward).collect();
            shell.cards = cards;
            // As a share link reads it: a two-way relation names no other board, nor its half.
            container.hide_people();
            shell.card_properties = container.card_properties;
        }
        Ok(shell)
    }

    /// A page of a wiki's site, or a card of a board's, with its body, as anybody reads
    /// it: naming nobody, and a reference keeping its identifier only for a page or a
    /// card of the site. Its comments and versions are not read.
    ///
    /// # Errors
    ///
    /// Returns 404 for anything but a live page or card of the site, and the store's
    /// error.
    pub async fn page(&self, page_id: &str) -> Result<Page, AppError> {
        if self.kind == ContainerKind::Wiki {
            let mut page = self.block_of_site(page_id).await?;
            let shown = self.shown_among(&page).await?;
            // A wiki has no properties of people: the writers and the mentions name one.
            page.hide_people(&PersonProperties::default());
            page.clear_references_but(&shown);
            accept_suggestions(&mut page);
            return Ok(Page::from(page));
        }
        let before = self.app.container(self.container_id()).await?;
        let mut card = self.block_of_site(page_id).await?;
        let shown = self.shown_among(&card).await?;
        for people in self.people_since(before.person_properties()).await? {
            card.hide_people(&people);
        }
        card.clear_references_but(&shown);
        accept_suggestions(&mut card);
        Ok(Page::from(card.outward()))
    }

    /// Those of the pages or cards the body of `block` names that the site shows: no
    /// card template, nothing of another container, nothing in the trash.
    async fn shown_among(&self, block: &Block) -> Result<HashSet<String>, AppError> {
        let mut named: Vec<&str> = block.body.iter().flat_map(Body::reference_ids).collect();
        named.sort_unstable();
        named.dedup();
        let store = self.app.store();
        Ok(store
            .public_site_blocks_among(self.container_id(), self.kind, &named)
            .await?)
    }

    /// The person properties of the site's board to hide what was read with: `before`,
    /// read before it, and, if they changed meanwhile, those read now. A property that
    /// became a person property between the two reads, its users set since, is one in
    /// the later; one that stopped being one, in the earlier. Hidden by each, what was
    /// read names nobody.
    ///
    /// # Errors
    ///
    /// Returns 404 for a container that went meanwhile, and the store's error.
    pub(crate) async fn people_since(
        &self,
        before: PersonProperties,
    ) -> Result<Vec<PersonProperties>, AppError> {
        let now = self.app.container(self.container_id()).await?;
        let now = now.person_properties();
        Ok(if now == before {
            vec![before]
        } else {
            vec![before, now]
        })
    }

    /// The title of a page of a wiki's site, or of a card of a board's, as [`Self::page`]
    /// reads it, without what its body names.
    ///
    /// # Errors
    ///
    /// As [`Self::page`].
    pub async fn page_title(&self, page_id: &str) -> Result<String, AppError> {
        Ok(self.block_of_site(page_id).await?.title)
    }

    /// The page `page_id` of a wiki's site, or the card of a board's that is no template,
    /// as stored.
    async fn block_of_site(&self, page_id: &str) -> Result<Block, AppError> {
        let id = self.container_id();
        if self.kind == ContainerKind::Wiki {
            return self.app.page_of(id, page_id).await;
        }
        let card = self.app.block(page_id).await.or_missing("page")?;
        if card.container_id != id || card.block_type != BlockType::Card || card.is_template() {
            return Err(AppError::not_found("page"));
        }
        Ok(card)
    }

    /// Whether the site shows the file `file_id`: in the body of one of its pages or
    /// cards, or in a card's preview, which is of its body. A file only an attachment, a
    /// comment or a card template has is not the site's, nor is it copied with it.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn shows_file(&self, file_id: &str) -> Result<bool, AppError> {
        // A name no stored file has is looked up nowhere: no NUL reaches the database.
        if !fvoci_model::is_file_id(file_id) {
            return Ok(false);
        }
        let store = self.app.store();
        Ok(store
            .public_site_shows_file(self.container_id(), self.kind, file_id)
            .await?)
    }

    /// The pages of a wiki's site, or the cards of a board's, whose title or text holds
    /// every word of `q` (at most the first eight), at most `limit` of them: those whose
    /// title holds every word first. Nothing for a `q` without a word. It is a search of
    /// the database as a member's is, within the search's time (`Search::deadline`): it
    /// waits for a turn among the searches of sites (`Search::sites`), then for one of
    /// the turns of the searches of the database, and holds both while its statement
    /// runs.
    ///
    /// # Errors
    ///
    /// Returns 503 with the reason `search_unavailable`, as for a member's search, if no
    /// turn was free in time or the search took too long; 404, as for an address that
    /// opens nothing, if the site was taken down or its search turned off while the
    /// search waited its turn; and the store's error.
    pub async fn search(&self, q: &str, limit: i64) -> Result<Vec<PublicSiteHit>, AppError> {
        let words: Vec<String> = q
            .split_whitespace()
            .take(SEARCH_MAX_WORDS)
            .map(str::to_owned)
            .collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let searches = self.app.search();
        let by = searches.deadline();
        let Some(_site_turn) = searches.sites().turn(by.into_std()).await else {
            return Err(search::unavailable());
        };
        let Some(_turn) = searches.database_turn(by).await else {
            return Err(search::unavailable());
        };
        // The site was open when the search came, and may not be now that it has its
        // turn: nothing is read of one closed meanwhile.
        if !self.still_searched().await? {
            return Err(AppError::not_found("site"));
        }
        let asked = SiteSearch {
            container_id: self.container_id(),
            kind: self.kind,
            words: &words,
            limit: limit.clamp(1, SITE_SEARCH_MAX_HITS),
            by: by.into_std(),
        };
        self.app
            .store()
            .search_public_site(&asked)
            .await?
            .ok_or_else(search::unavailable)
    }

    /// Whether its address still opens this site, with its search on, as when it was
    /// opened: not taken down, moved to another address or turned off since, nor its
    /// organization's public links, nor its container gone.
    async fn still_searched(&self) -> Result<bool, AppError> {
        let open = self.app.store().open_public_site(&self.site.slug).await?;
        Ok(open.is_some_and(|open| {
            open.site.container_id == self.site.container_id && open.site.allow_search
        }))
    }
}

#[cfg(feature = "test-util")]
impl App {
    /// Every turn of the searches of the database that is free, held until the turns are
    /// dropped: the server as busy as its searches of the database let it be.
    pub async fn hold_searches_of_the_database(&self) -> Vec<tokio::sync::OwnedSemaphorePermit> {
        let mut held = Vec::new();
        let now = tokio::time::Instant::now();
        while let Some(turn) = self.search().database_turn(now).await {
            held.push(turn);
        }
        held
    }
}

/// `block`'s body as a site shows it and copies it: as accepted, without the marks of
/// inline review ([`Body::accept_suggestions`]).
pub(super) fn accept_suggestions(block: &mut Block) {
    if let Some(body) = block.body.as_mut() {
        body.accept_suggestions();
    }
}

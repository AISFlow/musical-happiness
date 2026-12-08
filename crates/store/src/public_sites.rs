//! The sites of boards and wikis (`/s/{slug}`): their settings, kept in the
//! organization of the container, and the search of one site's pages or cards.
//!
//! A site's address is one over the server (`public_sites_slug_key`): a second site
//! that asks for an address another has, in any organization, is refused as taken. The
//! wall hides the other site, so the refusal comes from the index, not from a look.

use std::time::Instant;

use fvoci_model::{BlockType, ContainerKind, ContainerKinds, PublicSite, PublicSiteHit};

use crate::Store;
use crate::containers;
use crate::db::{Id, Row, Scope, Time};
use crate::error::{StoreError, Taken};

/// The index that keeps a site's address one over the server.
const SLUG_KEY: &str = "public_sites_slug_key";

/// The columns of a site, in the order [`site_of_row`] reads them from `first`.
pub(crate) const SITE_COLUMNS: &str = "s.container_id, s.slug, s.enabled, s.site_title, \
     s.site_description, s.allow_search, s.allow_template_clone, s.allow_indexing, \
     s.updated_at";

/// How many characters of text a hit shows before the first word it holds.
const SNIPPET_BEFORE: i64 = 60;

/// How many characters of text a hit shows in all.
const SNIPPET_CHARS: i64 = 200;

/// What a search of a site looks for ([`Store::search_public_site`]).
#[derive(Debug, Clone, Copy)]
pub struct SiteSearch<'a> {
    /// The board or the wiki of the site.
    pub container_id: &'a str,
    /// Whether the site is a board's, whose cards are searched, or a wiki's, whose pages.
    pub kind: ContainerKind,
    /// The words, each of which the title or the text holds, in any letter case; none
    /// empty.
    pub words: &'a [String],
    /// The most hits.
    pub limit: i64,
    /// When the search gives up.
    pub by: Instant,
}

impl Store {
    /// The site of a board or a wiki; `None` for one never published.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn public_site(&self, container_id: &str) -> Result<Option<PublicSite>, StoreError> {
        self.with_conn(async |scope| find_site(scope, container_id).await)
            .await
    }

    /// Publishes the board or the wiki `site.container_id` as `site` says, or changes
    /// its site, and returns the site as stored. Whether it is a board or a wiki is
    /// read under the lock of the container, which a site of no other kind waits on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if there is no such board or wiki,
    /// [`StoreError::Conflict`] with [`Taken::SiteSlug`] if another site has the
    /// address, and [`StoreError::Database`] if a statement fails, as the trigger
    /// `public_sites_of_shared_containers` fails one of the space of an account.
    pub async fn put_public_site(&self, site: &PublicSite) -> Result<PublicSite, StoreError> {
        self.transaction(async |scope| {
            let kind = containers::lock_container_of_kind(scope, &site.container_id).await?;
            if !kind.is_some_and(|kind| ContainerKinds::PUBLISHED.holds(kind)) {
                return Err(StoreError::not_found(format_args!(
                    "board ID={}",
                    site.container_id
                )));
            }
            let stored = PublicSite {
                updated_at: scope.now_millis(),
                ..site.clone()
            };
            upsert_site(scope, &stored).await.map_err(slug_taken)?;
            Ok(stored)
        })
        .await
    }

    /// Takes the site of a board or a wiki down and forgets it, its address with it:
    /// whether it had one.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the statement fails.
    pub async fn delete_public_site(&self, container_id: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("DELETE FROM public_sites WHERE container_id = ");
            sql.bind(Id(container_id));
            Ok(scope.execute(sql).await? > 0)
        })
        .await
    }

    /// Up to `search.limit` cards of a board or pages of a wiki whose title or text holds
    /// every word: the ones whose title holds every word first, then the most recently
    /// changed, then by identifier. Of nothing but that one container. `None` if the
    /// time ran out.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails otherwise than by the time.
    pub async fn search_public_site(
        &self,
        search: &SiteSearch<'_>,
    ) -> Result<Option<Vec<PublicSiteHit>>, StoreError> {
        let block_type = match search.kind {
            ContainerKind::Board => BlockType::Card,
            ContainerKind::Wiki => BlockType::Page,
            ContainerKind::Diary | ContainerKind::Course | ContainerKind::Trip => {
                return Ok(Some(Vec::new()));
            }
        };
        // A word with a NUL character is in no text stored; an empty one is in every text.
        if search
            .words
            .iter()
            .any(|word| word.is_empty() || word.contains('\0'))
        {
            return Ok(Some(Vec::new()));
        }
        let Some(first) = search.words.first() else {
            return Ok(Some(Vec::new()));
        };
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT b.id, b.title, substr(coalesce(b.body_text, ''), \
                 greatest(strpos(lower(coalesce(b.body_text, '')), lower(",
            );
            sql.bind(first.as_str())
                .push_bind(")) - ", SNIPPET_BEFORE)
                .push_bind("::integer, 1), ", SNIPPET_CHARS)
                .push("::integer) FROM blocks AS b WHERE b.container_id = ")
                .bind(Id(search.container_id))
                .push_bind(" AND b.type = ", block_type.as_str())
                .push(" AND ")
                // A card template is no card of the site.
                .push(&scope.json_is_not_true("b.fields", fvoci_model::TEMPLATE_FIELD));
            for word in search.words {
                sql.push(" AND (strpos(lower(b.title), lower(")
                    .bind(word.as_str())
                    .push(")) > 0 OR strpos(lower(coalesce(b.body_text, '')), lower(")
                    .bind(word.as_str())
                    .push(")) > 0)");
            }
            sql.push(" ORDER BY (");
            for (at, word) in search.words.iter().enumerate() {
                if at > 0 {
                    sql.push(" AND ");
                }
                sql.push("strpos(lower(b.title), lower(")
                    .bind(word.as_str())
                    .push(")) > 0");
            }
            sql.push_bind(") DESC, b.updated_at DESC, b.id LIMIT ", search.limit);
            let Some(rows) = scope.fetch_all_by(sql, search.by).await? else {
                return Ok(None);
            };
            rows.iter()
                .map(hit_of_row)
                .collect::<Result<_, _>>()
                .map(Some)
        })
        .await
    }
}

/// The hit a row of [`Store::search_public_site`] is: its text one line of words.
fn hit_of_row(row: &Row) -> Result<PublicSiteHit, StoreError> {
    let text = row.text(2)?;
    Ok(PublicSiteHit {
        id: row.id(0)?,
        title: row.text(1)?,
        snippet: text.split_whitespace().collect::<Vec<_>>().join(" "),
    })
}

/// The site of `container_id` in `scope`'s organization.
async fn find_site(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<Option<PublicSite>, StoreError> {
    let mut sql = scope.sql("SELECT ");
    sql.push(SITE_COLUMNS)
        .push(" FROM public_sites AS s WHERE s.container_id = ")
        .bind(Id(container_id));
    scope
        .fetch_optional(sql)
        .await?
        .map(|row| site_of_row(&row, 0))
        .transpose()
}

/// The site of a row whose columns from `first` on are [`SITE_COLUMNS`].
pub(crate) fn site_of_row(row: &Row, first: usize) -> Result<PublicSite, StoreError> {
    Ok(PublicSite {
        container_id: row.id(first)?,
        slug: row.text(first + 1)?,
        enabled: row.bool(first + 2)?,
        site_title: row.text(first + 3)?,
        site_description: row.text(first + 4)?,
        allow_search: row.bool(first + 5)?,
        allow_template_clone: row.bool(first + 6)?,
        allow_indexing: row.bool(first + 7)?,
        updated_at: row.time(first + 8)?,
    })
}

async fn upsert_site(scope: &mut Scope<'_>, site: &PublicSite) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "INSERT INTO public_sites (container_id, slug, enabled, site_title, site_description, \
         allow_search, allow_template_clone, allow_indexing, updated_at) VALUES (",
    );
    sql.bind(Id(&site.container_id))
        .push_bind(", ", site.slug.as_str())
        .push_bind(", ", site.enabled)
        .push_bind(", ", site.site_title.as_str())
        .push_bind(", ", site.site_description.as_str())
        .push_bind(", ", site.allow_search)
        .push_bind(", ", site.allow_template_clone)
        .push_bind(", ", site.allow_indexing)
        .push_bind(", ", Time(site.updated_at))
        .push(
            ") ON CONFLICT (org_id, container_id) DO UPDATE SET slug = EXCLUDED.slug, \
             enabled = EXCLUDED.enabled, site_title = EXCLUDED.site_title, \
             site_description = EXCLUDED.site_description, \
             allow_search = EXCLUDED.allow_search, \
             allow_template_clone = EXCLUDED.allow_template_clone, \
             allow_indexing = EXCLUDED.allow_indexing, updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// Reads the violation of [`SLUG_KEY`] as the address being taken.
fn slug_taken(error: StoreError) -> StoreError {
    match error {
        StoreError::Database(error)
            if error.as_database_error().is_some_and(|database| {
                database.is_unique_violation() && database.constraint() == Some(SLUG_KEY)
            }) =>
        {
            StoreError::Conflict(Taken::SiteSlug)
        }
        other => other,
    }
}

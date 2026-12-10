//! A board or a wiki published as a site at `/s/{slug}`: its settings as its admins
//! keep them, what anybody reads of it, and what a search of it finds.

use serde::{Deserialize, Serialize};

use crate::refusal::{RefusalReason, Refusals};
use crate::serde_util::is_zero;
use crate::{Block, Card, CardPropertyDefinition, ContainerKind, PageNode};

/// The most characters of a site's title.
const SITE_TITLE_MAX_CHARS: usize = 120;

/// The most characters of a site's description.
const SITE_DESCRIPTION_MAX_CHARS: usize = 300;

/// The fewest and the most characters of a site's address (`public_sites_slug_check`).
const SLUG_CHARS: std::ops::RangeInclusive<usize> = 4..=64;

/// Addresses no site has, whatever their length: the first segments of the server's own
/// paths, and words a reader takes for the server's own pages.
const RESERVED_SLUGS: [&str; 12] = [
    "admin",
    "api",
    "auth",
    "book",
    "dav",
    "login",
    "org",
    "s",
    "shared",
    "static",
    "w",
    "well-known",
];

/// Whether `slug` is an address a site may have: 4 to 64 small ASCII letters, digits
/// and hyphens, that begins and ends with a letter or a digit and is not reserved.
fn is_site_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    let edge =
        |byte: Option<&u8>| byte.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    SLUG_CHARS.contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && edge(bytes.first())
        && edge(bytes.last())
        && !RESERVED_SLUGS.contains(&slug)
}

/// The site of a board or a wiki, as its admins read and write it.
///
/// A container that was never published reads as a site that is not enabled, with no
/// address. Search in the site is allowed unless turned off; copying it as a template
/// and indexing by search engines are not, unless turned on.
#[expect(
    clippy::struct_excessive_bools,
    reason = "a site's switches are independent wire booleans its admins set one by one"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicSite {
    /// The board or the wiki published.
    #[serde(skip)]
    pub container_id: String,
    /// The address of the site, `/s/{slug}`: one over the server ([`PublicSite::is_address`]).
    /// Empty for a container never published, and for a site whose address another site
    /// took while it was in the trash, which is published again at an address of its own.
    pub slug: String,
    /// Whether anybody reads the site.
    pub enabled: bool,
    /// The site's title, at most 120 characters; empty for the container's own.
    pub site_title: String,
    /// What the site says of itself to readers and link previews, at most 300 characters.
    pub site_description: String,
    /// Whether readers search the site's pages or cards.
    pub allow_search: bool,
    /// Whether a signed-in reader copies the site into a workspace of their own.
    pub allow_template_clone: bool,
    /// Whether search engines are let index the site; otherwise it is `noindex`.
    pub allow_indexing: bool,
    /// When the settings last changed, in milliseconds since the Unix epoch; left out
    /// for a container that was never published.
    #[serde(skip_serializing_if = "is_zero")]
    pub updated_at: i64,
}

impl Default for PublicSite {
    fn default() -> Self {
        Self {
            container_id: String::new(),
            slug: String::new(),
            enabled: false,
            site_title: String::new(),
            site_description: String::new(),
            allow_search: true,
            allow_template_clone: false,
            allow_indexing: false,
            updated_at: 0,
        }
    }
}

impl PublicSite {
    /// Whether `slug` is an address a site may have: 4 to 64 small ASCII letters,
    /// digits and hyphens, that begins and ends with a letter or a digit and is not one
    /// of the server's own. What is not is the address of no site, and is not looked up.
    #[must_use]
    pub fn is_address(slug: &str) -> bool {
        is_site_slug(slug)
    }

    /// Checks what an admin asks the site to be: an address a site may have, and a
    /// title and a description no longer than they may be. The title and the
    /// description are trimmed first.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused.
    pub fn validate(&mut self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if self.slug.is_empty() {
            refused.refuse("slug", RefusalReason::Required, "a site needs an address");
        } else if !is_site_slug(&self.slug) {
            refused.refuse(
                "slug",
                RefusalReason::InvalidFormat,
                "an address is 4 to 64 small letters, digits and hyphens, not at its ends, \
                 and not one of the server's own",
            );
        }
        self.site_title = self.site_title.trim().to_owned();
        self.site_description = self.site_description.trim().to_owned();
        for (member, text, most) in [
            ("siteTitle", &self.site_title, SITE_TITLE_MAX_CHARS),
            (
                "siteDescription",
                &self.site_description,
                SITE_DESCRIPTION_MAX_CHARS,
            ),
        ] {
            if text.chars().count() > most {
                refused.refuse(
                    member,
                    RefusalReason::TooLong,
                    format!("{member} has at most {most} characters"),
                );
            }
            if text.chars().any(char::is_control) {
                refused.refuse(
                    member,
                    RefusalReason::InvalidCharacters,
                    format!("{member} holds a control character"),
                );
            }
        }
        refused.into_result()
    }
}

/// A site as anybody reads it, without signing in: its words, what it lets readers do,
/// and the tree of a wiki's pages or a board's views and cards. Nothing of it names a
/// user: no member, no maker, no person of a card.
#[expect(
    clippy::struct_excessive_bools,
    reason = "what a site lets readers do, and whether its cards are all, are independent wire booleans"
)]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PublicSiteShell {
    /// The site's address.
    pub slug: String,
    /// The site's title: its own, or else the container's.
    pub site_title: String,
    /// What the site says of itself.
    pub site_description: String,
    /// Whether the site is a wiki's or a board's.
    pub container_kind: ContainerKind,
    /// The container's icon; empty for none.
    pub icon: String,
    /// Whether readers search the site (`searchPublicSite`).
    pub allow_search: bool,
    /// Whether a signed-in reader copies the site (`clonePublicSite`).
    pub allow_template_clone: bool,
    /// Whether search engines are let index the site.
    pub allow_indexing: bool,
    /// When the container or the site last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
    /// A wiki's pages without their bodies, by `order`; empty for a board.
    pub pages: Vec<PageNode>,
    /// A board's properties of cards; empty for a wiki.
    pub card_properties: Vec<CardPropertyDefinition>,
    /// A board's views, naming nobody; empty for a wiki.
    pub views: Vec<Block>,
    /// A board's cards without their bodies, oldest first: at most 500
    /// ([`PublicSiteShell::CARDS_MAX`]); empty for a wiki.
    pub cards: Vec<Card>,
    /// Whether `cards` holds every card of the board.
    pub cards_complete: bool,
}

impl PublicSiteShell {
    /// The most cards a board's site lists: the oldest first, as a board lists them.
    pub const CARDS_MAX: usize = 500;
}

/// A page or a card a search of a site finds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PublicSiteHit {
    /// The page's or the card's identifier, which `getPublicSitePage` reads.
    pub id: String,
    /// Its title.
    pub title: String,
    /// A piece of its text around the first word found; empty where only the title
    /// holds it.
    pub snippet: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_small_letters_digits_and_inner_hyphens() {
        for good in ["docs", "team-handbook", "a1b2", "0000", &"x".repeat(64)] {
            assert!(is_site_slug(good), "{good}");
        }
        for bad in [
            "",
            "abc",
            "-docs",
            "docs-",
            "Docs",
            "do cs",
            "doc_s",
            "문서들이다",
            &"x".repeat(65),
            "well-known",
            "shared",
            "static",
        ] {
            assert!(!is_site_slug(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_site_is_refused_for_every_member_that_is_wrong() {
        let mut site = PublicSite {
            slug: "API".to_owned(),
            site_title: format!("  {}  ", "t".repeat(121)),
            site_description: "line\u{7}".to_owned(),
            ..PublicSite::default()
        };
        let refused = site.validate().expect_err("three members are wrong");
        let members: Vec<&str> = refused.iter().map(|r| r.pointer.as_str()).collect();
        assert_eq!(
            members,
            ["/slug", "/siteTitle", "/siteDescription"],
            "{refused:?}"
        );

        let mut site = PublicSite {
            slug: "handbook".to_owned(),
            site_title: "  Handbook  ".to_owned(),
            ..PublicSite::default()
        };
        site.validate().expect("a good site");
        assert_eq!(site.site_title, "Handbook", "the title is trimmed");
    }
}

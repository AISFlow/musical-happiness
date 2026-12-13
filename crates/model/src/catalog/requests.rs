//! The bodies that make and change catalogs, checked once into what the store writes.

use serde::Deserialize;

use super::text::{Blank, clean_line, clean_text};
use super::{
    CATALOG_DESCRIPTION_MAX_CHARS, CATALOG_ICON_MAX_CHARS, CATALOG_TITLE_MAX_CHARS,
    CatalogCategory, ENTRY_MAPS_URL_MAX_CHARS,
};
use crate::refusal::{RefusalReason, Refusals};

/// The body that makes a catalog.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateCatalog {
    /// Its title (1..=100 characters).
    #[schema(min_length = 1, max_length = 100)]
    pub title: String,
    /// What it collects.
    pub category: CatalogCategory,
    /// An emoji or two shown beside the title.
    #[serde(default)]
    #[schema(max_length = 16)]
    pub icon: String,
    /// What it is about (at most 1,000 characters).
    #[serde(default)]
    #[schema(max_length = 1000)]
    pub description: String,
}

/// A catalog as the store makes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCatalog {
    /// Its title.
    pub title: String,
    /// What it collects.
    pub category: CatalogCategory,
    /// Its icon.
    pub icon: String,
    /// Its description.
    pub description: String,
}

impl CreateCatalog {
    /// The catalog the body asks for.
    ///
    /// # Errors
    ///
    /// Returns every member that is blank, too long, or holds control characters.
    pub fn check(&self) -> Result<NewCatalog, Refusals> {
        let mut refused = Refusals::new();
        let title = clean_line(
            &self.title,
            "title",
            CATALOG_TITLE_MAX_CHARS,
            Blank::Refused,
            &mut refused,
        );
        let icon = clean_line(
            &self.icon,
            "icon",
            CATALOG_ICON_MAX_CHARS,
            Blank::Allowed,
            &mut refused,
        );
        let description = clean_text(
            &self.description,
            "description",
            CATALOG_DESCRIPTION_MAX_CHARS,
            Blank::Allowed,
            &mut refused,
        );
        refused.into_result()?;
        Ok(NewCatalog {
            title,
            category: self.category,
            icon,
            description,
        })
    }
}

/// The body that changes a catalog: what it leaves out stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PatchCatalog {
    /// Its new title.
    #[schema(min_length = 1, max_length = 100)]
    pub title: Option<String>,
    /// What it collects now.
    pub category: Option<CatalogCategory>,
    /// Its new icon; empty for none.
    #[schema(max_length = 16)]
    pub icon: Option<String>,
    /// Its new description.
    #[schema(max_length = 1000)]
    pub description: Option<String>,
    /// Where it stands now in the workspace's list of catalogs.
    pub sort_order: Option<i64>,
}

/// A change of a catalog as the store writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogChange {
    /// Its new title.
    pub title: Option<String>,
    /// Its new category.
    pub category: Option<CatalogCategory>,
    /// Its new icon.
    pub icon: Option<String>,
    /// Its new description.
    pub description: Option<String>,
    /// Its new place in the list.
    pub sort_order: Option<i64>,
}

impl PatchCatalog {
    /// The change the body asks for.
    ///
    /// # Errors
    ///
    /// Returns every member that is blank where it may not be, too long, or holds control
    /// characters.
    pub fn check(&self) -> Result<CatalogChange, Refusals> {
        let mut refused = Refusals::new();
        let mut line = |raw: &Option<String>, member: &str, max: usize, blank: Blank| {
            raw.as_deref()
                .map(|raw| clean_line(raw, member, max, blank, &mut refused))
        };
        let title = line(
            &self.title,
            "title",
            CATALOG_TITLE_MAX_CHARS,
            Blank::Refused,
        );
        let icon = line(&self.icon, "icon", CATALOG_ICON_MAX_CHARS, Blank::Allowed);
        let description = self.description.as_deref().map(|raw| {
            clean_text(
                raw,
                "description",
                CATALOG_DESCRIPTION_MAX_CHARS,
                Blank::Allowed,
                &mut refused,
            )
        });
        refused.into_result()?;
        Ok(CatalogChange {
            title,
            category: self.category,
            icon,
            description,
            sort_order: self.sort_order,
        })
    }
}

/// The body that asks the server to read a place offline from a map link or coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ParseCatalogLocation {
    /// A Google or Apple Maps link, decimal coordinates, or DMS coordinates (at most 2,048 characters).
    #[schema(max_length = 2048)]
    pub text: String,
}

impl ParseCatalogLocation {
    /// Checks `text` and returns the trimmed input.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] when `text` is empty, holds NUL, or exceeds [`ENTRY_MAPS_URL_MAX_CHARS`].
    pub fn check(&self) -> Result<&str, Refusals> {
        let mut refused = Refusals::new();
        let trimmed = self.text.trim();
        if trimmed.is_empty() {
            refused.refuse("text", RefusalReason::Required, "text is required");
        } else if trimmed.chars().count() > ENTRY_MAPS_URL_MAX_CHARS {
            refused.refuse(
                "text",
                RefusalReason::TooLong,
                format!("text must be at most {ENTRY_MAPS_URL_MAX_CHARS} characters"),
            );
        } else if trimmed.contains('\0') {
            refused.refuse(
                "text",
                RefusalReason::InvalidCharacters,
                "text cannot contain NUL characters",
            );
        }
        refused.into_result()?;
        Ok(trimmed)
    }
}

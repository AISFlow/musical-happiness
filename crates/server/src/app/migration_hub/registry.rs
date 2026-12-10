//! Extensible migration format registry and concept-bridge taxonomy of
//! `/w/{workspaceId}/migrations/{inspect,commit}` (the wire types are in `wire.rs`).
//!
//! An importer plugs into this hub by adding a [`MigrationFormat`] variant, one row in
//! [`MIGRATION_REGISTRY`], its place in the two content sniffers
//! (`inspect::dispatch_inspection` and `commit::sniff_commit_format`), and a match arm
//! in `inspect.rs` and `commit.rs`. The academic formats of `29V` (Anki
//! `.apkg`, EndNote XML / `.enw` / BibTeX / RIS, Common Cartridge `.imscc`) are
//! inspected and committed in `academic.rs`.

use std::fmt;
use std::str::FromStr;

use fvoci_model::ContainerKind;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

/// Maximum standalone multipart payload accepted by `/migrations/inspect` (`64 MiB`).
pub const MAX_INSPECT_MULTIPART_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum entries permitted in [`super::CommitMigrationRequest::author_map`].
pub(super) const MAX_AUTHOR_MAP_ENTRIES: usize = 500;

/// Maximum Unicode scalar values permitted in an external author key.
pub(super) const MAX_AUTHOR_KEY_CHARS: usize =
    crate::app::import::staged_authors::MAX_AUTHOR_KEY_CHARS;

/// Maximum detected external authors returned by `/migrations/inspect`.
pub(super) const MAX_DETECTED_AUTHORS: usize =
    crate::app::import::staged_authors::MAX_DETECTED_AUTHORS;

/// Registered migration formats supported by the soft-landing migration hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MigrationFormat {
    /// Native fvoci v1 `.fvoci` / `.zip` archive (`version.json` + `container.jsonl`).
    Fvoci,
    /// Notion Markdown & CSV `.zip` export (including nested `.zip` archives).
    #[serde(alias = "notion_zip")]
    Notion,
    /// Obsidian vault or plain Markdown folder `.zip` export (`[[wikilinks]]`, `#tags`).
    #[serde(alias = "obsidian_zip", alias = "markdown_zip")]
    Obsidian,
    /// Trello board `.json` export.
    #[serde(alias = "trello_json")]
    Trello,
    /// Structured office document (`.hwp`, `.hwpx`, `.docx`) imported as a Wiki page.
    #[serde(
        alias = "office_document",
        alias = "hwp",
        alias = "hwpx",
        alias = "docx"
    )]
    Document,
    /// Tabular spreadsheet (`.xlsx`, `.csv`, `.tsv`) imported as a Board with typed cards.
    #[serde(alias = "xlsx", alias = "csv", alias = "tsv")]
    Spreadsheet,
    /// Anki deck package (`.apkg`: `collection.anki21` or `collection.anki2` and its
    /// `media`) imported as the importer's own FSRS cards, its media in a private course.
    #[serde(alias = "apkg")]
    Anki,
    /// A bibliography (EndNote XML or `.enw`, BibTeX `.bib`, RIS `.ris`) imported into
    /// the importer's paper library, deduplicated by DOI or citekey.
    #[serde(
        alias = "endnote",
        alias = "enw",
        alias = "bibtex",
        alias = "bib",
        alias = "ris"
    )]
    Bibliography,
    /// IMS Common Cartridge (`.imscc`, as Canvas and Moodle export a course) imported as
    /// a Course: its modules as chapters and units, its pages, quizzes and files in them.
    #[serde(alias = "imscc", alias = "canvas", alias = "moodle")]
    CommonCartridge,
}

impl MigrationFormat {
    /// Wire identifier of this format.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fvoci => "fvoci",
            Self::Notion => "notion",
            Self::Obsidian => "obsidian",
            Self::Trello => "trello",
            Self::Document => "document",
            Self::Spreadsheet => "spreadsheet",
            Self::Anki => "anki",
            Self::Bibliography => "bibliography",
            Self::CommonCartridge => "common_cartridge",
        }
    }

    /// Looks up the static registry descriptor for this format.
    #[must_use]
    pub const fn descriptor(self) -> &'static MigrationFormatDescriptor {
        match self {
            Self::Fvoci => &MIGRATION_REGISTRY[0],
            Self::Notion => &MIGRATION_REGISTRY[1],
            Self::Obsidian => &MIGRATION_REGISTRY[2],
            Self::Trello => &MIGRATION_REGISTRY[3],
            Self::Document => &MIGRATION_REGISTRY[4],
            Self::Spreadsheet => &MIGRATION_REGISTRY[5],
            Self::Anki => &MIGRATION_REGISTRY[6],
            Self::Bibliography => &MIGRATION_REGISTRY[7],
            Self::CommonCartridge => &MIGRATION_REGISTRY[8],
        }
    }
}

impl fmt::Display for MigrationFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string does not name any registered [`MigrationFormat`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported migration format: {0:?}")]
pub struct ParseMigrationFormatError(String);

impl FromStr for MigrationFormat {
    type Err = ParseMigrationFormatError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "fvoci" => Ok(Self::Fvoci),
            "notion" | "notion_zip" => Ok(Self::Notion),
            "obsidian" | "obsidian_zip" | "markdown_zip" => Ok(Self::Obsidian),
            "trello" | "trello_json" => Ok(Self::Trello),
            "document" | "office_document" | "hwp" | "hwpx" | "docx" => Ok(Self::Document),
            "spreadsheet" | "xlsx" | "csv" | "tsv" => Ok(Self::Spreadsheet),
            "anki" | "apkg" => Ok(Self::Anki),
            "bibliography" | "endnote" | "enw" | "bibtex" | "bib" | "ris" => Ok(Self::Bibliography),
            "common_cartridge" | "imscc" | "canvas" | "moodle" => Ok(Self::CommonCartridge),
            other => Err(ParseMigrationFormatError(other.to_owned())),
        }
    }
}

/// Mental-model concept bridge group highlighted in the Soft-Landing Wizard UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConceptBridgeKey {
    /// Native fvoci workspace or container backup archive.
    Fvoci,
    /// Notion workspaces, pages, and databases.
    Notion,
    /// Obsidian vaults, Markdown notes, `[[wikilinks]]`, and `#tags`.
    Obsidian,
    /// Trello boards, Jira projects, Linear issues, and Asana tasks.
    TrelloJiraLinear,
    /// Confluence spaces and Hancom HWP/HWPX or Microsoft Word DOCX documents.
    ConfluenceOffice,
    /// Evernote notebooks, Google Keep notes, and Day One journals.
    EvernoteKeepDayOne,
    /// Excel `.xlsx` workbooks and `.csv` / `.tsv` spreadsheets.
    SpreadsheetCsv,
    /// Anki decks, EndNote libraries and Canvas or Moodle courses (학술 · 강의).
    AcademicLms,
}

/// Destination fvoci module family created or populated by a migration format.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MigrationTargetModule {
    /// Structured Kanban/Table/Calendar/Timeline/Gallery board (`ContainerKind::Board`).
    Board,
    /// Hierarchical document wiki (`ContainerKind::Wiki`).
    Wiki,
    /// Personal 3-year daily diary (`ContainerKind::Diary`).
    Diary,
    /// Structured journal / log entries (`29T`).
    Journal,
    /// Feed / bookmark / reading collection (`29U`).
    Reader,
    /// The importer's paper library (`library_items`), from a bibliography.
    Library,
    /// The importer's own FSRS flashcards (`fsrs_cards`), from an Anki deck.
    Flashcards,
    /// Course / study curriculum (`ContainerKind::Course`).
    Course,
}

impl MigrationTargetModule {
    /// Maps a [`ContainerKind`] to its corresponding [`MigrationTargetModule`].
    #[must_use]
    pub const fn from_container_kind(kind: ContainerKind) -> Self {
        match kind {
            ContainerKind::Board | ContainerKind::Trip => Self::Board,
            ContainerKind::Wiki => Self::Wiki,
            ContainerKind::Diary => Self::Diary,
            ContainerKind::Journal => Self::Journal,
            ContainerKind::Course => Self::Course,
        }
    }
}

/// Static descriptor row registering a migration format in [`MIGRATION_REGISTRY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MigrationFormatDescriptor {
    /// Registered format identifier.
    pub format: MigrationFormat,
    /// Default human-readable source product name when no finer sub-type applies.
    pub source_product: &'static str,
    /// UI concept & terminology bridge key activated when this format is detected.
    pub concept_bridge_key: ConceptBridgeKey,
    /// Lowercase file extensions recognized by this format.
    pub extensions: &'static [&'static str],
    /// Default target modules when the archive creates standard containers.
    pub default_target_modules: &'static [MigrationTargetModule],
}

/// Authoritative table of registered migration formats.
///
/// Parallel importer waves (`29R`–`29V`) register their descriptors here.
pub const MIGRATION_REGISTRY: &[MigrationFormatDescriptor] = &[
    MigrationFormatDescriptor {
        format: MigrationFormat::Fvoci,
        source_product: "fvoci Archive",
        concept_bridge_key: ConceptBridgeKey::Fvoci,
        extensions: &["fvoci", "zip"],
        default_target_modules: &[MigrationTargetModule::Board, MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Notion,
        source_product: "Notion",
        concept_bridge_key: ConceptBridgeKey::Notion,
        extensions: &["zip"],
        default_target_modules: &[MigrationTargetModule::Wiki, MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Obsidian,
        source_product: "Obsidian / Markdown",
        concept_bridge_key: ConceptBridgeKey::Obsidian,
        extensions: &["zip"],
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Trello,
        source_product: "Trello",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: &["json"],
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Document,
        source_product: "HWP / Word Document",
        concept_bridge_key: ConceptBridgeKey::ConfluenceOffice,
        extensions: &["hwp", "hwpx", "docx"],
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Spreadsheet,
        source_product: "Excel / CSV",
        concept_bridge_key: ConceptBridgeKey::SpreadsheetCsv,
        extensions: &["xlsx", "csv", "tsv"],
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Anki,
        source_product: "Anki",
        concept_bridge_key: ConceptBridgeKey::AcademicLms,
        extensions: &["apkg"],
        default_target_modules: &[MigrationTargetModule::Flashcards],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Bibliography,
        source_product: "EndNote",
        concept_bridge_key: ConceptBridgeKey::AcademicLms,
        extensions: &["xml", "enw", "bib", "ris"],
        default_target_modules: &[MigrationTargetModule::Library],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::CommonCartridge,
        source_product: "Canvas / Moodle",
        concept_bridge_key: ConceptBridgeKey::AcademicLms,
        extensions: &["imscc"],
        default_target_modules: &[MigrationTargetModule::Course],
    },
];

/// Formats the canonical in-app URL path for `container_id` of `kind` inside `workspace_id`.
#[must_use]
pub fn container_route_path(workspace_id: &str, kind: ContainerKind, container_id: &str) -> String {
    let section = match kind {
        ContainerKind::Board => "boards",
        ContainerKind::Wiki => "wikis",
        ContainerKind::Diary => "diaries",
        ContainerKind::Journal => "journals",
        ContainerKind::Course => "courses",
        ContainerKind::Trip => "trips",
    };
    format!("/w/{workspace_id}/{section}/{container_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_maps_to_its_own_registry_descriptor_and_parses_back() {
        let all = [
            MigrationFormat::Fvoci,
            MigrationFormat::Notion,
            MigrationFormat::Obsidian,
            MigrationFormat::Trello,
            MigrationFormat::Document,
            MigrationFormat::Spreadsheet,
            MigrationFormat::Anki,
            MigrationFormat::Bibliography,
            MigrationFormat::CommonCartridge,
        ];
        assert_eq!(MIGRATION_REGISTRY.len(), all.len());
        for format in all {
            let desc = format.descriptor();
            assert_eq!(desc.format, format);
            assert_ne!(desc.source_product, "");
            assert_ne!(desc.extensions.len(), 0);
            assert_eq!(format.as_str().parse::<MigrationFormat>(), Ok(format));
        }
    }

    #[test]
    fn container_route_path_matches_web_router_paths() {
        assert_eq!(
            container_route_path("ws-1", ContainerKind::Board, "b-1"),
            "/w/ws-1/boards/b-1"
        );
        assert_eq!(
            container_route_path("ws-1", ContainerKind::Wiki, "wk-1"),
            "/w/ws-1/wikis/wk-1"
        );
        assert_eq!(
            container_route_path("ws-1", ContainerKind::Course, "c-1"),
            "/w/ws-1/courses/c-1"
        );
    }
}

//! Extensible migration format registry, concept-bridge taxonomy, and wire types for
//! `/w/{workspaceId}/migrations/{inspect,commit}`.
//!
//! Sibling importer waves (`29R` Confluence/Jira, `29S` Evernote/Google Keep, `29T`
//! `.ics`/Day One, `29U` OPML/Google Maps, `29V` Anki `.apkg`/BibTeX/EndNote/`.imscc`)
//! plug into this hub by adding a [`MigrationFormat`] variant, one row in
//! [`MIGRATION_REGISTRY`], and a match arm in `inspect.rs` and `commit.rs`.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use fvoci_model::ContainerKind;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

use crate::app::import::{ImportCounts, ImportSummary, ImportWarning, ImportWarningCode};

/// Maximum standalone multipart payload accepted by `/migrations/inspect` (`64 MiB`).
pub const MAX_INSPECT_MULTIPART_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum entries permitted in [`CommitMigrationRequest::author_map`].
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
    /// Reference catalog / bibliography / deck (`29V`).
    Catalog,
    /// Course / study curriculum (`ContainerKind::Course`, `29V`).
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
];

/// JSON request body for `POST /w/{workspaceId}/migrations/inspect` when inspecting an
/// already-uploaded TUS `purpose=import` archive session.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectMigrationRequest {
    /// Completed TUS upload identifier (`purpose=import`). Left open so `/migrations/commit`
    /// can commit it without re-uploading.
    pub upload_id: String,
}

/// One external author discovered during dry-run migration inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DetectedMigrationAuthor {
    /// Deterministic external author identifier used as key in `authorMap`.
    pub external_key: String,
    /// Human-readable display name from the source export.
    pub display_name: String,
    /// Source email address when present in the export, or `null`.
    pub email: Option<String>,
    /// Suggested active workspace member UUID in the target workspace, or `null`.
    pub suggested_member_id: Option<String>,
}

/// Active non-guest member of the target workspace eligible as an `authorMap` target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MigrationWorkspaceMember {
    /// Active workspace member UUID.
    pub id: String,
    /// Member username (handle).
    pub username: String,
    /// Member display name (empty when unset).
    pub display_name: String,
}

/// Dry-run inspection preview returned by `POST /w/{workspaceId}/migrations/inspect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InspectMigrationResponse {
    /// Automatically detected migration format.
    pub detected_format: MigrationFormat,
    /// Human-readable name of the detected source tool (e.g. `"Notion"`, `"Trello"`).
    pub source_product: String,
    /// Concept & terminology bridge key matching the detected source tool.
    pub concept_bridge_key: ConceptBridgeKey,
    /// Destination fvoci modules that committing this archive will populate.
    pub target_modules: Vec<MigrationTargetModule>,
    /// Estimated cards, pages, units, entries, and comments to be created.
    pub estimated_items: usize,
    /// Bundled local attachment/image count (or external linked attachment count for Trello).
    pub attachment_count: usize,
    /// External authors discovered in the export with workspace member suggestions.
    pub detected_authors: Vec<DetectedMigrationAuthor>,
    /// Active non-guest members of the target workspace eligible for `authorMap`.
    pub available_members: Vec<MigrationWorkspaceMember>,
    /// Non-fatal degradation or skipped-item notices surfaced during dry-run analysis.
    pub warnings: Vec<ImportWarning>,
}

/// Request body for `POST /w/{workspaceId}/migrations/commit`.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitMigrationRequest {
    /// Completed TUS `purpose=import` upload identifier to commit and clean up.
    pub upload_id: String,
    /// Explicit format to commit as; when omitted, auto-detected via the format sniffer.
    #[serde(default)]
    #[schema(nullable = false)]
    pub format: Option<MigrationFormat>,
    /// Optional mapping from `DetectedMigrationAuthor.externalKey` to active workspace
    /// member UUIDs. Unmapped external authors fall back to the importing user with a
    /// preserved `"가져옴: <name>"` attribution note.
    #[serde(default)]
    #[schema(nullable = false)]
    pub author_map: BTreeMap<String, String>,
    /// When `true`, skips creating containers whose `(kind, title)` already exist in the
    /// workspace instead of creating a duplicate copy.
    #[serde(default)]
    #[schema(nullable = false)]
    pub skip_duplicates: bool,
}

/// Direct jump metadata for a container created by `POST /w/{workspaceId}/migrations/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreatedMigrationContainer {
    /// Newly created container UUID.
    pub id: String,
    /// Container kind (`board`, `wiki`, `course`, `diary`, `trip`).
    pub kind: ContainerKind,
    /// Display title of the container.
    pub title: String,
    /// Canonical in-app route path (e.g. `"/w/{workspaceId}/boards/{id}"`).
    pub path: String,
}

/// Result summary returned inside [`CommitMigrationResponse`] with the accurate
/// [`MigrationFormat`] that was committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MigrationSummary {
    /// Registered migration format that was committed.
    pub format: MigrationFormat,
    /// Counts of items stored in the workspace.
    pub imported: ImportCounts,
    /// Native archive members left out because they are not in the workspace.
    pub members_left_out: usize,
    /// Identifiers of the newly created containers, in creation order.
    pub container_ids: Vec<String>,
    /// Items skipped during conversion or duplicate filtering.
    pub skipped: Vec<ImportWarning>,
    /// Non-fatal degradation notices (e.g. external URLs kept as links).
    pub warnings: Vec<ImportWarning>,
    /// Number of additional skipped items or warnings omitted past the warning cap.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub warnings_omitted: usize,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference"
)]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl MigrationSummary {
    /// Creates an empty summary for `format`.
    #[must_use]
    pub fn new(format: MigrationFormat) -> Self {
        Self {
            format,
            imported: ImportCounts::default(),
            members_left_out: 0,
            container_ids: Vec::new(),
            skipped: Vec::new(),
            warnings: Vec::new(),
            warnings_omitted: 0,
        }
    }

    /// Converts an [`ImportSummary`] into a [`MigrationSummary`] stamped with `format`.
    #[must_use]
    pub fn from_import(format: MigrationFormat, summary: ImportSummary) -> Self {
        Self {
            format,
            imported: summary.imported,
            members_left_out: summary.members_left_out,
            container_ids: summary.container_ids,
            skipped: summary.skipped,
            warnings: summary.warnings,
            warnings_omitted: summary.warnings_omitted,
        }
    }

    /// Records a skipped item, bounded by the summary warning cap.
    pub fn push_skipped(
        &mut self,
        code: ImportWarningCode,
        item: impl AsRef<str>,
        reason: impl Into<String>,
    ) {
        let mut inner = ImportSummary {
            skipped: std::mem::take(&mut self.skipped),
            warnings_omitted: self.warnings_omitted,
            ..ImportSummary::default()
        };
        inner.push_skipped(code, item, reason);
        self.skipped = inner.skipped;
        self.warnings_omitted = inner.warnings_omitted;
    }

    /// Records a non-fatal warning, bounded by the summary warning cap.
    pub fn push_warning(
        &mut self,
        code: ImportWarningCode,
        item: impl AsRef<str>,
        reason: impl Into<String>,
    ) {
        let mut inner = ImportSummary {
            warnings: std::mem::take(&mut self.warnings),
            warnings_omitted: self.warnings_omitted,
            ..ImportSummary::default()
        };
        inner.push_warning(code, item, reason);
        self.warnings = inner.warnings;
        self.warnings_omitted = inner.warnings_omitted;
    }
}

/// Commit result returned by `POST /w/{workspaceId}/migrations/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CommitMigrationResponse {
    /// Counts, created container IDs, skipped items, and warnings.
    pub summary: MigrationSummary,
    /// Newly created containers with direct 1-click navigation paths for the Launchpad.
    pub created_containers: Vec<CreatedMigrationContainer>,
    /// Format that was committed.
    pub detected_format: MigrationFormat,
    /// Human-readable source product name.
    pub source_product: String,
    /// Concept & terminology bridge key for tailored post-import launchpad tips.
    pub concept_bridge_key: ConceptBridgeKey,
}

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

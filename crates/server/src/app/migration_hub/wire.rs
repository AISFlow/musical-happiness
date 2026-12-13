//! Wire types of `POST /w/{workspaceId}/migrations/{inspect,commit}`: the dry-run
//! preview, the commit request and the summary the Launchpad reads.

use std::collections::BTreeMap;

use fvoci_model::ContainerKind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::registry::{ConceptBridgeKey, MigrationFormat, MigrationTargetModule};
use crate::app::import::{ImportCounts, ImportSummary, ImportWarning, ImportWarningCode};

/// JSON request body for `POST /w/{workspaceId}/migrations/inspect` when inspecting an
/// already-uploaded TUS `purpose=import` archive session.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectMigrationRequest {
    /// Completed TUS upload identifier (`purpose=import`). Left open so `/migrations/commit`
    /// can commit it without re-uploading.
    pub upload_id: String,
    /// The format to read the upload as: needed for another app's export whose file
    /// looks like another's (a tracker's CSV, Apple Notes, Roam). When omitted the
    /// format is sniffed; when it names a format the hub sniffs, the file must be one.
    #[serde(default)]
    #[schema(nullable = false)]
    pub format: Option<MigrationFormat>,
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
#[derive(Debug, Clone, Deserialize, ToSchema)]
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
    /// For an Anki deck: whether each card keeps where Anki's reviews left it (its
    /// interval, reviews, lapses and ease become its FSRS stability, difficulty and due
    /// date), or starts new. Kept unless `false`.
    #[serde(default = "keeps")]
    #[schema(nullable = false, default = true)]
    pub keep_scheduling: bool,
}

const fn keeps() -> bool {
    true
}

impl Default for CommitMigrationRequest {
    fn default() -> Self {
        Self {
            upload_id: String::new(),
            format: None,
            author_map: BTreeMap::new(),
            skip_duplicates: false,
            keep_scheduling: true,
        }
    }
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

    /// Records a structured spreadsheet import warning, bounded by the summary warning cap.
    pub fn push_spreadsheet_warning(
        &mut self,
        item: impl AsRef<str>,
        warning: fvoci_model::SpreadsheetWarning,
    ) {
        let mut inner = ImportSummary {
            warnings: std::mem::take(&mut self.warnings),
            warnings_omitted: self.warnings_omitted,
            ..ImportSummary::default()
        };
        inner.push_spreadsheet_warning(item, warning);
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

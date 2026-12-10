//! The source format of an import, and how the pages of an export of notes are grouped.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

use crate::error::AppError;

/// The source format of an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ImportFormat {
    /// Native fvoci version 1 `.fvoci` ZIP archive.
    #[default]
    Fvoci,
    /// Trello board JSON export.
    Trello,
    /// Notion Markdown and CSV ZIP export.
    Notion,
    /// An Obsidian vault as a ZIP: its notes become a wiki.
    Obsidian,
    /// RFC 5545 iCalendar `.ics` export (Google, Apple, or Outlook Calendar).
    Ics,
    /// Todoist CSV or JSON export.
    Todoist,
    /// `TickTick` CSV or JSON backup export.
    Ticktick,
    /// Microsoft To Do CSV or JSON export.
    MsTodo,
    /// Day One `.zip` journal export (personal-space diary only).
    Dayone,
    /// Confluence space export ZIP (HTML, storage-format XML or Markdown) into a wiki.
    Confluence,
    /// Jira issues (CSV or JSON) into a board.
    Jira,
    /// Linear issues (CSV or JSON) into a board.
    Linear,
    /// GitHub issues (JSON) into a board.
    Github,
    /// Asana tasks (CSV or JSON) into a board.
    Asana,
    /// Evernote notebook export (`.enex`): its notes become the pages of a wiki.
    Evernote,
    /// Google Keep in a Google Takeout `.zip`: its notes become the pages of a wiki.
    Keep,
    /// Bear backup (`.bear2bk`), a `TextPack`, or a `.zip` of `TextBundles` and Markdown notes.
    Bear,
    /// Apple Notes exported as HTML or Markdown files in a `.zip`, its folders kept.
    AppleNotes,
    /// Logseq graph `.zip`: `pages/` and `journals/`, the journals by day.
    Logseq,
    /// Roam Research graph: its JSON export, or a `.zip` of its JSON or Markdown export.
    Roam,
}

/// How the pages of an export of notes are grouped in the wiki they are imported into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteGrouping {
    /// As the export has them: its folders and notebooks, the journals of an outliner by day.
    #[default]
    None,
    /// Each note under the year and the month it was made in (`2024` › `2024-03`).
    Month,
}

impl ImportFormat {
    /// Every format, in the order the import dialog offers them.
    pub const ALL: [Self; 20] = [
        Self::Fvoci,
        Self::Trello,
        Self::Notion,
        Self::Obsidian,
        Self::Ics,
        Self::Todoist,
        Self::Ticktick,
        Self::MsTodo,
        Self::Dayone,
        Self::Confluence,
        Self::Jira,
        Self::Linear,
        Self::Github,
        Self::Asana,
        Self::Evernote,
        Self::Keep,
        Self::Bear,
        Self::AppleNotes,
        Self::Logseq,
        Self::Roam,
    ];

    /// Wire representation of the import format.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fvoci => "fvoci",
            Self::Trello => "trello",
            Self::Notion => "notion",
            Self::Obsidian => "obsidian",
            Self::Ics => "ics",
            Self::Todoist => "todoist",
            Self::Ticktick => "ticktick",
            Self::MsTodo => "mstodo",
            Self::Dayone => "dayone",
            Self::Confluence => "confluence",
            Self::Jira => "jira",
            Self::Linear => "linear",
            Self::Github => "github",
            Self::Asana => "asana",
            Self::Evernote => "evernote",
            Self::Keep => "keep",
            Self::Bear => "bear",
            Self::AppleNotes => "applenotes",
            Self::Logseq => "logseq",
            Self::Roam => "roam",
        }
    }

    /// Whether this format can append cards directly onto an existing board (`boardId`).
    #[must_use]
    pub const fn supports_target_board(self) -> bool {
        matches!(
            self,
            Self::Ics | Self::Todoist | Self::Ticktick | Self::MsTodo
        )
    }

    /// Whether the format is one of notes, whose pages [`NoteGrouping`] arranges.
    #[must_use]
    pub const fn is_notes(self) -> bool {
        matches!(
            self,
            Self::Evernote | Self::Keep | Self::Bear | Self::AppleNotes | Self::Logseq | Self::Roam
        )
    }

    /// The file extensions an upload of this format may have, in small letters.
    #[must_use]
    pub const fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Fvoci => &["fvoci", "zip"],
            Self::Trello | Self::Github => &["json"],
            Self::Notion
            | Self::Obsidian
            | Self::Dayone
            | Self::Confluence
            | Self::Keep
            | Self::AppleNotes
            | Self::Logseq => &["zip"],
            Self::Ics => &["ics", "ical"],
            Self::Todoist
            | Self::Ticktick
            | Self::MsTodo
            | Self::Jira
            | Self::Linear
            | Self::Asana => &["csv", "json"],
            Self::Evernote => &["enex"],
            Self::Bear => &["bear2bk", "textpack", "textbundle", "zip"],
            Self::Roam => &["json", "zip"],
        }
    }

    /// Validates that an uploaded file name and byte size match this import format: the
    /// bytes are not empty and the name ends in one of [`Self::extensions`].
    ///
    /// # Errors
    ///
    /// Returns 400 Bad Request when the upload is empty or its extension does not match
    /// this format.
    pub fn validate_upload(self, file_name: &str, size: i64) -> Result<(), AppError> {
        if size <= 0 {
            return Err(AppError::bad_request("cannot import an empty file"));
        }
        let ext = Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if ext.is_some_and(|ext| self.extensions().contains(&ext.as_str())) {
            return Ok(());
        }
        let expected = self
            .extensions()
            .iter()
            .map(|ext| format!(".{ext}"))
            .collect::<Vec<_>>()
            .join(" or ");
        Err(AppError::bad_request(format_args!(
            "import format `{self}` requires a {expected} file"
        )))
    }
}

impl fmt::Display for ImportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned when a string names no supported [`ImportFormat`].
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("unsupported import format: {0:?}")]
pub struct ParseImportFormatError(String);

impl FromStr for ImportFormat {
    type Err = ParseImportFormatError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|format| format.as_str() == value)
            .ok_or_else(|| ParseImportFormatError(value.to_owned()))
    }
}

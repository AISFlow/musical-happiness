//! The table of the formats registered in the hub, one row a format.

use super::{ConceptBridgeKey, MigrationFormat, MigrationTargetModule};
use crate::app::import::summary::ImportFormat;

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

/// Authoritative table of registered migration formats: the hub's own, then the exports
/// of other apps the import route reads (`29T`, `29R`, `29S`), each with the import
/// route's extensions.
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
    MigrationFormatDescriptor {
        format: MigrationFormat::Ics,
        source_product: "iCalendar",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Ics.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Todoist,
        source_product: "Todoist",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Todoist.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Ticktick,
        source_product: "TickTick",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Ticktick.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::MsTodo,
        source_product: "Microsoft To Do",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::MsTodo.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Dayone,
        source_product: "Day One",
        concept_bridge_key: ConceptBridgeKey::EvernoteKeepDayOne,
        extensions: ImportFormat::Dayone.extensions(),
        default_target_modules: &[MigrationTargetModule::Diary],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Confluence,
        source_product: "Confluence",
        concept_bridge_key: ConceptBridgeKey::ConfluenceOffice,
        extensions: ImportFormat::Confluence.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Jira,
        source_product: "Jira",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Jira.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Linear,
        source_product: "Linear",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Linear.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Github,
        source_product: "GitHub Issues",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Github.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Asana,
        source_product: "Asana",
        concept_bridge_key: ConceptBridgeKey::TrelloJiraLinear,
        extensions: ImportFormat::Asana.extensions(),
        default_target_modules: &[MigrationTargetModule::Board],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Evernote,
        source_product: "Evernote",
        concept_bridge_key: ConceptBridgeKey::EvernoteKeepDayOne,
        extensions: ImportFormat::Evernote.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Keep,
        source_product: "Google Keep",
        concept_bridge_key: ConceptBridgeKey::EvernoteKeepDayOne,
        extensions: ImportFormat::Keep.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Bear,
        source_product: "Bear",
        concept_bridge_key: ConceptBridgeKey::EvernoteKeepDayOne,
        extensions: ImportFormat::Bear.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::AppleNotes,
        source_product: "Apple Notes",
        concept_bridge_key: ConceptBridgeKey::EvernoteKeepDayOne,
        extensions: ImportFormat::AppleNotes.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Logseq,
        source_product: "Logseq",
        concept_bridge_key: ConceptBridgeKey::Obsidian,
        extensions: ImportFormat::Logseq.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
    MigrationFormatDescriptor {
        format: MigrationFormat::Roam,
        source_product: "Roam Research",
        concept_bridge_key: ConceptBridgeKey::Obsidian,
        extensions: ImportFormat::Roam.extensions(),
        default_target_modules: &[MigrationTargetModule::Wiki],
    },
];

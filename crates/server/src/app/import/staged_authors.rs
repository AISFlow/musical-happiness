//! Bounded, block-ID-keyed external author metadata collected during archive conversion.
//!
//! External converters (Trello JSON, Notion/Obsidian ZIP) attach [`StagedAuthors`] to their
//! [`super::staged::StagedArchive`] directly while building cards, pages, and comments so
//! author mapping matches every block by its exact generated `block.id` instead of fragile
//! title lookups or misaligned positional zips.

use std::collections::{BTreeMap, HashMap};

use unicode_normalization::UnicodeNormalization as _;

use super::summary::truncate_chars;

/// Maximum Unicode scalar values permitted in an external author key.
pub(crate) const MAX_AUTHOR_KEY_CHARS: usize = 200;

/// Maximum detected external authors surfaced during inspection.
pub(crate) const MAX_DETECTED_AUTHORS: usize = 200;

/// Maximum characters kept in an extracted external display name or email.
pub(crate) const MAX_DISPLAY_CHARS: usize = 120;

/// Maximum distinct external authors accepted from a single CSV cell.
pub(crate) const MAX_AUTHORS_PER_CELL: usize = 16;

/// Maximum distinct external authors retained per individual block.
const MAX_AUTHORS_PER_BLOCK: usize = 16;

/// Maximum characters of a Markdown entry's prefix inspected for YAML frontmatter.
const FRONTMATTER_SCAN_CHARS: usize = 4096;

/// Raw external author candidate extracted during archive conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StagedAuthor {
    pub(crate) external_key: String,
    pub(crate) display_name: String,
    pub(crate) email: Option<String>,
}

/// Block-ID-keyed author attribution metadata collected alongside a [`super::staged::StagedArchive`].
#[derive(Debug, Default)]
pub(crate) struct StagedAuthors {
    /// Deduplicated external authors discovered across the export (deterministic order).
    pub(crate) authors: Vec<StagedAuthor>,
    /// Generated `block.id` -> `(external_key, display_name)` candidates in priority order.
    pub(crate) by_block_id: HashMap<String, Vec<(String, String)>>,
    /// External linked attachment count (e.g. Trello links on kept open cards).
    pub(crate) external_attachments: usize,
}

/// Accumulates deduplicated external authors and exact `block.id` attributions in one pass.
#[derive(Debug, Default)]
pub(crate) struct AuthorCollector {
    seen: BTreeMap<String, StagedAuthor>,
    by_block_id: HashMap<String, Vec<(String, String)>>,
    external_attachments: usize,
}

impl AuthorCollector {
    /// Registers an external author candidate without tying it to a specific block.
    pub(crate) fn record_author(&mut self, author: StagedAuthor) {
        self.seen
            .entry(author.external_key.clone())
            .or_insert(author);
        if self.seen.len() > MAX_DETECTED_AUTHORS {
            self.seen.pop_last();
        }
    }

    /// Associates one or more external authors with the exact generated `block_id`.
    pub(crate) fn record_block(
        &mut self,
        block_id: &str,
        authors: impl IntoIterator<Item = StagedAuthor>,
    ) {
        for author in authors {
            let entry = self.by_block_id.entry(block_id.to_owned()).or_default();
            if entry.len() < MAX_AUTHORS_PER_BLOCK
                && !entry.iter().any(|(k, _)| k == &author.external_key)
            {
                entry.push((author.external_key.clone(), author.display_name.clone()));
            }
            self.record_author(author);
        }
    }

    /// Associates pre-resolved `(external_key, display_name)` pairs with `block_id`.
    pub(crate) fn record_block_pairs(
        &mut self,
        block_id: &str,
        pairs: impl IntoIterator<Item = (String, String)>,
    ) {
        let entry = self.by_block_id.entry(block_id.to_owned()).or_default();
        for (key, name) in pairs {
            if entry.len() >= MAX_AUTHORS_PER_BLOCK {
                break;
            }
            if !entry.iter().any(|(k, _)| k == &key) {
                entry.push((key, name));
            }
        }
    }

    /// Adds kept external linked attachments (e.g. from open Trello cards).
    pub(crate) fn add_external_attachments(&mut self, count: usize) {
        self.external_attachments = self.external_attachments.saturating_add(count);
    }

    /// Finalizes the bounded [`StagedAuthors`] bundle.
    pub(crate) fn finish(self) -> StagedAuthors {
        StagedAuthors {
            authors: self.seen.into_values().take(MAX_DETECTED_AUTHORS).collect(),
            by_block_id: self.by_block_id,
            external_attachments: self.external_attachments,
        }
    }
}

/// Normalizes a person display name into a whitespace-free lowercase NFC token.
pub(crate) fn normalize_person_token(text: &str) -> String {
    text.trim()
        .nfc()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Normalizes a container title for case-insensitive NFC duplicate matching.
pub(crate) fn normalize_dup_title(title: &str) -> String {
    title.trim().nfc().flat_map(char::to_lowercase).collect()
}

/// Extracts an optional external author from YAML frontmatter (`author:`, `created_by:`,
/// `owner:`, `작성자:`) at the start of `markdown`.
pub(crate) fn extract_frontmatter_author(markdown: &str) -> Option<StagedAuthor> {
    let prefix = fvoci_model::first_chars(markdown, FRONTMATTER_SCAN_CHARS);
    let trimmed = prefix.trim_start_matches('\u{FEFF}');
    let rest = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))?;
    let (yaml, _) = rest.split_once("\n---")?;
    for line in yaml.lines().take(40) {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "author" | "created_by" | "created by" | "owner" | "작성자"
        ) {
            let clean_val = v.trim().trim_matches(['"', '\'']);
            if let Some((display, email)) = split_name_and_email(clean_val) {
                return Some(named_author(&display, email));
            }
        }
    }
    None
}

/// Finds the preferred author column index in a Notion CSV header row (preferring creator
/// columns over assignee/editor columns).
pub(crate) fn find_csv_author_column(headers: &[String]) -> Option<usize> {
    headers
        .iter()
        .position(|h| {
            matches!(
                h.trim().to_ascii_lowercase().as_str(),
                "created by" | "author" | "owner" | "작성자"
            )
        })
        .or_else(|| {
            headers.iter().position(|h| {
                matches!(
                    h.trim().to_ascii_lowercase().as_str(),
                    "assignee" | "last edited by" | "담당자"
                )
            })
        })
}

/// Parses a comma-separated Notion CSV author cell into deduplicated [`StagedAuthor`] items.
pub(crate) fn parse_csv_author_cell(cell: &str) -> Vec<StagedAuthor> {
    let mut out: Vec<StagedAuthor> = Vec::new();
    for part in cell.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if out.len() >= MAX_AUTHORS_PER_CELL {
            break;
        }
        if let Some((display, email)) = split_name_and_email(part) {
            let author = named_author(&display, email);
            if !out
                .iter()
                .any(|existing| existing.external_key == author.external_key)
            {
                out.push(author);
            }
        }
    }
    out
}

/// An author keyed by the email when there is one (two people may share a name), else
/// by the name.
fn named_author(display: &str, email: Option<String>) -> StagedAuthor {
    let key = match &email {
        Some(email) => format!("author:{}", email.trim().to_lowercase()),
        None => format!("author:{}", normalize_person_token(display)),
    };
    StagedAuthor {
        external_key: truncate_chars(&key, MAX_AUTHOR_KEY_CHARS),
        display_name: truncate_chars(display, MAX_DISPLAY_CHARS),
        email,
    }
}

/// Splits `"Name <user@example.com>"`, `"user@example.com"`, or `"Name"` into bounded
/// `(display_name, Option<email>)`.
pub(crate) fn split_name_and_email(raw: &str) -> Option<(String, Option<String>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((head, tail)) = trimmed.split_once('<')
        && let Some((addr, _)) = tail.split_once('>')
        && addr.contains('@')
    {
        let name = head.trim();
        let display = if name.is_empty() { addr.trim() } else { name };
        return Some((
            truncate_chars(display, MAX_DISPLAY_CHARS),
            Some(truncate_chars(addr.trim(), MAX_DISPLAY_CHARS)),
        ));
    }
    if trimmed.contains('@') && !trimmed.contains(' ') {
        let local = trimmed.split('@').next().unwrap_or(trimmed);
        return Some((
            truncate_chars(local, MAX_DISPLAY_CHARS),
            Some(truncate_chars(trimmed, MAX_DISPLAY_CHARS)),
        ));
    }
    Some((truncate_chars(trimmed, MAX_DISPLAY_CHARS), None))
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use fvoci_model::{BlockType, PageLimits};
    use serde_json::json;

    use crate::app::import::bundle::SafeBundle;
    use crate::app::import::notion::convert_notion_bundle;
    use crate::app::import::summary::BundleLimits;
    use crate::app::import::trello::convert_trello_bytes;
    use crate::app::import::trello_wire::{MAX_CARD_MEMBERS, MAX_TRELLO_MEMBERS};
    use crate::error::Reason;

    #[test]
    fn trello_rejects_oversized_members_and_card_members_arrays_with_413() {
        let too_many_members = format!(
            r#"{{"name":"x","lists":[],"cards":[],"members":[{}]}}"#,
            vec!["{}"; MAX_TRELLO_MEMBERS + 1].join(",")
        );
        let err = convert_trello_bytes(too_many_members.as_bytes(), &BundleLimits::default())
            .expect_err("must reject > MAX_TRELLO_MEMBERS with 413");
        assert_eq!(err.status(), 413);
        assert_eq!(err.reason(), Some(Reason::ArchiveTooLarge));

        let too_many_card_members = format!(
            r#"{{"name":"x","lists":[],"cards":[{{"id":"c1","name":"a","idMembers":[{}]}}]}}"#,
            vec!["\"m\""; MAX_CARD_MEMBERS + 1].join(",")
        );
        let err = convert_trello_bytes(too_many_card_members.as_bytes(), &BundleLimits::default())
            .expect_err("must reject > MAX_CARD_MEMBERS with 413");
        assert_eq!(err.status(), 413);
        assert_eq!(err.reason(), Some(Reason::ArchiveTooLarge));
    }

    fn trello_edge_case_payload() -> Vec<u8> {
        serde_json::to_vec(&json!({
            "name": "Edge Cases",
            "members": [
                { "id": "m-alice", "fullName": "Alice", "username": "alice" },
                { "id": "m-bob", "fullName": "Bob", "username": "bob" }
            ],
            "lists": [
                { "id": "l-open", "name": "Open", "closed": false, "pos": 1.0 },
                { "id": "l-closed", "name": "Archived", "closed": true, "pos": 2.0 }
            ],
            "cards": [
                { "id": "c-closed", "name": "Old Closed Card", "closed": true, "idList": "l-open", "pos": 0.5, "idMembers": ["m-alice"], "attachments": [{ "name": "Ignored", "url": "https://example.com/closed.pdf" }] },
                { "id": "c-in-closed-list", "name": "Closed List Card", "closed": false, "idList": "l-closed", "pos": 0.8, "idMembers": ["m-alice"], "attachments": [{ "name": "Ignored2", "url": "https://example.com/list.pdf" }] },
                { "id": "c-dup-1", "name": "Same Title", "closed": false, "idList": "l-open", "pos": 1.0, "idMembers": ["m-alice"], "attachments": [{ "name": "Kept", "url": "https://example.com/kept.pdf" }] },
                { "id": "c-dup-2", "name": "Same Title", "closed": false, "idList": "l-open", "pos": 2.0, "idMembers": ["m-bob"], "attachments": [] }
            ],
            "actions": [
                {
                    "type": "commentCard",
                    "date": "2026-11-01T08:00:00.000Z",
                    "data": { "text": "Archived card comment", "card": { "id": "c-closed" } },
                    "memberCreator": { "id": "m-alice", "fullName": "Alice", "username": "alice" }
                },
                {
                    "type": "commentCard",
                    "date": "2026-11-01T09:00:00.000Z",
                    "data": { "text": "Anonymous comment", "card": { "id": "c-dup-1" } }
                },
                {
                    "type": "commentCard",
                    "date": "2026-11-01T19:00:00+09:00",
                    "data": { "text": "Bob at 10:00Z via +09:00", "card": { "id": "c-dup-1" } },
                    "memberCreator": { "id": "m-bob", "fullName": "Bob", "username": "bob" }
                },
                {
                    "type": "commentCard",
                    "date": "2026-11-01T11:00:00.000Z",
                    "data": { "text": "Alice at 11:00Z", "card": { "id": "c-dup-1" } },
                    "memberCreator": { "id": "m-alice", "fullName": "Alice", "username": "alice" }
                }
            ]
        }))
        .expect("serialize trello fixture")
    }

    #[test]
    fn trello_attributes_comments_and_duplicate_title_cards_by_exact_block_id() {
        let payload = trello_edge_case_payload();

        let staged = convert_trello_bytes(&payload, &BundleLimits::default()).expect("convert");
        assert_eq!(
            staged.authors.external_attachments, 1,
            "closed cards and cards in closed lists must not inflate attachment count"
        );
        let blocks = &staged.containers[0].blocks;
        let cards: Vec<_> = blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Card)
            .collect();
        assert_eq!(cards.len(), 2);
        assert_eq!(
            staged.authors.by_block_id.get(&cards[0].id),
            Some(&vec![("trello:m-alice".to_owned(), "Alice".to_owned())])
        );
        assert_eq!(
            staged.authors.by_block_id.get(&cards[1].id),
            Some(&vec![("trello:m-bob".to_owned(), "Bob".to_owned())])
        );

        let comments: Vec<_> = blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Comment)
            .collect();
        assert_eq!(comments.len(), 3);
        assert_eq!(
            staged.authors.by_block_id.get(&comments[0].id),
            None,
            "missing memberCreator comment has no external author and does not shift later comments"
        );
        assert_eq!(
            staged.authors.by_block_id.get(&comments[1].id),
            Some(&vec![("trello:m-bob".to_owned(), "Bob".to_owned())]),
            "timezone-offset timestamp sorts numerically (10:00Z before 11:00Z) and maps to Bob"
        );
        assert_eq!(
            staged.authors.by_block_id.get(&comments[2].id),
            Some(&vec![("trello:m-alice".to_owned(), "Alice".to_owned())])
        );
    }

    #[tokio::test]
    async fn bundle_scans_csv_beyond_250_markdown_files_and_separates_duplicate_titles() {
        let mut cursor = Cursor::new(Vec::new());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            writer
                .start_file("FolderA/Notes.md", opts)
                .expect("start md");
            writer
                .write_all(b"---\nauthor: Alice\n---\n# Notes A\n")
                .expect("write");
            writer
                .start_file("FolderB/Notes.md", opts)
                .expect("start md");
            writer
                .write_all(b"---\nauthor: Bob\n---\n# Notes B\n")
                .expect("write");
            for i in 0..255_usize {
                writer
                    .start_file(format!("Bulk/Page_{i:03}.md"), opts)
                    .expect("start bulk");
                writer.write_all(b"# Bulk page\n").expect("write bulk");
            }
            writer
                .start_file("z_Database.csv", opts)
                .expect("start csv");
            writer
                .write_all(b"Name,Created by\nShared,Carol\nShared,Dave\n")
                .expect("write csv");
            writer.finish().expect("finish zip");
        }
        let dir = std::env::temp_dir().join(format!("fvoci-bundle-test-{}", fvoci_model::new_id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let zip_path = dir.join("bundle.zip");
        std::fs::write(&zip_path, cursor.into_inner()).expect("write zip");

        let limits = BundleLimits::default();
        let bundle = SafeBundle::open(&zip_path, &dir, limits)
            .await
            .expect("open bundle");
        let staged = convert_notion_bundle(&bundle, &limits, PageLimits::default())
            .await
            .expect("convert");
        let _ = std::fs::remove_dir_all(&dir);

        let wiki = staged
            .containers
            .iter()
            .find(|c| c.container.kind == fvoci_model::ContainerKind::Wiki)
            .expect("wiki");
        let notes: Vec<_> = wiki
            .blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Page && b.title == "Notes")
            .collect();
        assert_eq!(notes.len(), 2);
        let mut by_body = Vec::new();
        for p in &notes {
            let text = serde_json::to_string(&p.body).unwrap_or_default();
            let author = staged.authors.by_block_id[&p.id][0].1.as_str();
            if text.contains("Notes A") {
                assert_eq!(
                    author, "Alice",
                    "FolderA/Notes.md must be attributed to Alice"
                );
                by_body.push("A");
            } else if text.contains("Notes B") {
                assert_eq!(author, "Bob", "FolderB/Notes.md must be attributed to Bob");
                by_body.push("B");
            }
        }
        by_body.sort_unstable();
        assert_eq!(by_body, vec!["A", "B"]);

        let board = staged
            .containers
            .iter()
            .find(|c| c.container.kind == fvoci_model::ContainerKind::Board)
            .expect("board from csv placed after 255 markdown files");
        let cards: Vec<_> = board
            .blocks
            .iter()
            .filter(|b| b.block_type == BlockType::Card && b.title == "Shared")
            .collect();
        assert_eq!(cards.len(), 2);
        assert_eq!(staged.authors.by_block_id[&cards[0].id][0].1, "Carol");
        assert_eq!(staged.authors.by_block_id[&cards[1].id][0].1, "Dave");
    }

    #[test]
    fn csv_author_cell_and_collector_are_deduplicated_and_bounded() {
        use super::{
            AuthorCollector, MAX_AUTHORS_PER_BLOCK, MAX_AUTHORS_PER_CELL, MAX_DETECTED_AUTHORS,
            StagedAuthor, parse_csv_author_cell,
        };
        let repeated = "Alice, ".repeat(20_000);
        assert_eq!(parse_csv_author_cell(&repeated).len(), 1);
        let many = (0..64)
            .map(|i| format!("User{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        assert_eq!(parse_csv_author_cell(&many).len(), MAX_AUTHORS_PER_CELL);
        let mut collector = AuthorCollector::default();
        for i in 0..(MAX_DETECTED_AUTHORS + 50) {
            let a = StagedAuthor {
                external_key: format!("k:{i:04}"),
                display_name: format!("U{i}"),
                email: None,
            };
            collector.record_block("blk-1", [a.clone(), a]);
        }
        assert_eq!(collector.seen.len(), MAX_DETECTED_AUTHORS);
        assert_eq!(collector.by_block_id["blk-1"].len(), MAX_AUTHORS_PER_BLOCK);
    }
}

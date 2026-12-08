//! Bounded external author scanners for Trello JSON exports, Notion CSV author columns,
//! and Markdown YAML frontmatter.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use unicode_normalization::UnicodeNormalization as _;

use super::authors::{RawExternalAuthor, normalize_person_token};
use super::registry::{MAX_AUTHOR_KEY_CHARS, MAX_DETECTED_AUTHORS};
use crate::app::import::bundle::{SafeBundle, check_json_safety};
use crate::app::import::summary::{BundleLimits, truncate_chars};
use crate::error::AppError;

/// Maximum characters kept in an extracted external display name or email.
const MAX_DISPLAY_CHARS: usize = 120;

/// Maximum Markdown/CSV files sampled for author metadata during inspect.
const MAX_FRONTMATTER_FILES: usize = 250;

/// Maximum characters of a Markdown entry's prefix inspected for YAML frontmatter.
const FRONTMATTER_SCAN_CHARS: usize = 4096;

/// Extracted author annotations for a Trello board export.
#[derive(Debug, Default)]
pub(super) struct TrelloAuthorIndex {
    pub(super) authors: Vec<RawExternalAuthor>,
    /// Ordered `commentCard` external author keys (aligned with sorted `commentCard` actions).
    pub(super) comment_keys_by_card_and_order: Vec<(String, String, String)>,
    /// Card normalized title -> `(external_key, display_name)` pairs.
    pub(super) card_authors_by_title: HashMap<String, Vec<(String, String)>>,
    pub(super) attachment_links: usize,
}

/// Extracted author annotations for a Notion or Obsidian ZIP bundle.
#[derive(Debug, Default)]
pub(super) struct BundleAuthorIndex {
    pub(super) authors: Vec<RawExternalAuthor>,
    /// Normalized page/card title -> `(external_key, display_name)`.
    pub(super) by_item_title: HashMap<String, (String, String)>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloInspectWire {
    members: Vec<TrelloMemberWire>,
    cards: Vec<TrelloCardAuthorWire>,
    actions: Vec<TrelloActionAuthorWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloMemberWire {
    id: String,
    full_name: Option<String>,
    username: Option<String>,
    email: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloCardAuthorWire {
    id: String,
    name: String,
    closed: bool,
    id_members: Vec<String>,
    attachments: Vec<TrelloAttachmentWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloAttachmentWire {
    url: String,
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloActionAuthorWire {
    #[serde(rename = "type")]
    action_type: String,
    date: Option<String>,
    data: TrelloActionDataWire,
    member_creator: Option<TrelloMemberWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloActionDataWire {
    card: Option<TrelloCardRefWire>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct TrelloCardRefWire {
    id: String,
    name: Option<String>,
}

/// Scans Trello JSON bytes for board members, card assignees, comment authors, and
/// external attachment links.
pub(super) fn scan_trello_authors(
    bytes: &[u8],
    limits: &BundleLimits,
) -> Result<TrelloAuthorIndex, AppError> {
    let clean = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    check_json_safety(clean, limits.max_json_nesting_depth)?;
    let parsed: TrelloInspectWire = serde_json::from_slice(clean)
        .map_err(|error| AppError::bad_request(format_args!("invalid Trello JSON: {error}")))?;

    let mut seen: BTreeMap<String, RawExternalAuthor> = BTreeMap::new();
    let mut key_by_member_id: HashMap<String, (String, String)> = HashMap::new();
    for member in &parsed.members {
        if let Some(raw) = trello_member_to_author(member) {
            if !member.id.trim().is_empty() {
                key_by_member_id.insert(
                    member.id.trim().to_owned(),
                    (raw.external_key.clone(), raw.display_name.clone()),
                );
            }
            seen.entry(raw.external_key.clone()).or_insert(raw);
        }
    }

    let mut card_title_by_id: HashMap<String, String> = HashMap::new();
    let mut card_authors_by_title: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut attachment_links = 0_usize;
    for card in &parsed.cards {
        if card.closed {
            continue;
        }
        let title = card.name.trim().nfc().collect::<String>();
        card_title_by_id.insert(card.id.clone(), title.clone());
        attachment_links = attachment_links.saturating_add(
            card.attachments
                .iter()
                .filter(|att| !att.url.trim().is_empty() || !att.name.trim().is_empty())
                .count(),
        );
        for mid in &card.id_members {
            if let Some(pair) = key_by_member_id.get(mid.trim()) {
                card_authors_by_title
                    .entry(title.clone())
                    .or_default()
                    .push(pair.clone());
            }
        }
    }

    let comments = collect_trello_comment_authors(&parsed.actions, &card_title_by_id, &mut seen);
    Ok(TrelloAuthorIndex {
        authors: seen.into_values().take(MAX_DETECTED_AUTHORS).collect(),
        comment_keys_by_card_and_order: comments,
        card_authors_by_title,
        attachment_links,
    })
}

fn collect_trello_comment_authors(
    actions: &[TrelloActionAuthorWire],
    card_title_by_id: &HashMap<String, String>,
    seen: &mut BTreeMap<String, RawExternalAuthor>,
) -> Vec<(String, String, String)> {
    let mut sorted: Vec<(&str, &TrelloActionAuthorWire)> = actions
        .iter()
        .filter(|act| act.action_type == "commentCard")
        .map(|act| (act.date.as_deref().unwrap_or(""), act))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut comment_keys = Vec::new();
    for (_, action) in sorted {
        let Some(raw) = action
            .member_creator
            .as_ref()
            .and_then(trello_member_to_author)
        else {
            continue;
        };
        let card_title = action
            .data
            .card
            .as_ref()
            .and_then(|c| {
                card_title_by_id
                    .get(&c.id)
                    .cloned()
                    .or_else(|| c.name.as_deref().map(|n| n.trim().nfc().collect()))
            })
            .unwrap_or_default();
        comment_keys.push((
            card_title,
            raw.external_key.clone(),
            raw.display_name.clone(),
        ));
        seen.entry(raw.external_key.clone()).or_insert(raw);
    }
    comment_keys
}

fn trello_member_to_author(member: &TrelloMemberWire) -> Option<RawExternalAuthor> {
    let display = member
        .full_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            member
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;
    let raw_key = if !member.id.trim().is_empty() {
        format!("trello:{}", member.id.trim())
    } else if let Some(u) = member
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!("trello:{u}")
    } else {
        format!("trello:{display}")
    };
    let email = member
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(|s| truncate_chars(s, MAX_DISPLAY_CHARS));
    Some(RawExternalAuthor {
        external_key: truncate_chars(&raw_key, MAX_AUTHOR_KEY_CHARS),
        display_name: truncate_chars(display, MAX_DISPLAY_CHARS),
        email,
    })
}

/// Scans Notion CSV author columns and Markdown YAML frontmatter (`author:` / `created_by:`)
/// inside a validated [`SafeBundle`].
pub(super) async fn scan_bundle_authors(
    bundle: &SafeBundle,
    limits: &BundleLimits,
) -> Result<BundleAuthorIndex, AppError> {
    let deadline = std::time::Instant::now() + limits.parse_timeout;
    let mut seen: BTreeMap<String, RawExternalAuthor> = BTreeMap::new();
    let mut by_item_title: HashMap<String, (String, String)> = HashMap::new();
    let mut scanned_files = 0_usize;

    for entry in bundle.entries() {
        if scanned_files >= MAX_FRONTMATTER_FILES || seen.len() >= MAX_DETECTED_AUTHORS {
            break;
        }
        let ext = super::inspect::lowercase_extension(&entry.path);
        if matches!(ext.as_deref(), Some("md" | "markdown")) {
            scanned_files += 1;
            let text = bundle
                .read_text_before(entry, limits.max_text_entry_bytes, deadline)
                .await?;
            let prefix = fvoci_model::first_chars(&text, FRONTMATTER_SCAN_CHARS);
            if let Some((display, email)) = parse_frontmatter_author(prefix) {
                let key = format!("author:{}", normalize_person_token(&display));
                let safe_key = truncate_chars(&key, MAX_AUTHOR_KEY_CHARS);
                let safe_name = truncate_chars(&display, MAX_DISPLAY_CHARS);
                let stem = entry.path.rsplit('/').next().unwrap_or(&entry.path);
                let clean_title = crate::app::import::notion::strip_notion_id(
                    stem.rsplit_once('.').map_or(stem, |(s, _)| s),
                );
                by_item_title.insert(
                    clean_title.nfc().collect(),
                    (safe_key.clone(), safe_name.clone()),
                );
                seen.entry(safe_key.clone()).or_insert(RawExternalAuthor {
                    external_key: safe_key,
                    display_name: safe_name,
                    email,
                });
            }
        } else if ext.as_deref() == Some("csv") {
            scanned_files += 1;
            let text = bundle
                .read_text_before(entry, limits.max_text_entry_bytes, deadline)
                .await?;
            collect_csv_authors(&text, &mut seen, &mut by_item_title);
        }
    }

    Ok(BundleAuthorIndex {
        authors: seen.into_values().take(MAX_DETECTED_AUTHORS).collect(),
        by_item_title,
    })
}

fn parse_frontmatter_author(prefix: &str) -> Option<(String, Option<String>)> {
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
            if let Some(parsed) = split_name_and_email(clean_val) {
                return Some(parsed);
            }
        }
    }
    None
}

fn collect_csv_authors(
    raw: &str,
    seen: &mut BTreeMap<String, RawExternalAuthor>,
    by_item_title: &mut HashMap<String, (String, String)>,
) {
    let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .has_headers(true)
        .from_reader(clean.as_bytes());
    let Ok(headers) = reader.headers() else {
        return;
    };
    let author_col = headers.iter().position(|h| {
        matches!(
            h.trim().to_ascii_lowercase().as_str(),
            "created by" | "author" | "assignee" | "owner" | "last edited by" | "작성자" | "담당자"
        )
    });
    let Some(col_idx) = author_col else {
        return;
    };
    for record in reader.records().take(500).flatten() {
        let title = record.get(0).unwrap_or("").trim();
        let Some(cell) = record.get(col_idx).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        for part in cell.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Some((display, email)) = split_name_and_email(part) else {
                continue;
            };
            let key = format!("author:{}", normalize_person_token(&display));
            let safe_key = truncate_chars(&key, MAX_AUTHOR_KEY_CHARS);
            let safe_name = truncate_chars(&display, MAX_DISPLAY_CHARS);
            if !title.is_empty() {
                by_item_title
                    .entry(title.nfc().collect())
                    .or_insert_with(|| (safe_key.clone(), safe_name.clone()));
            }
            seen.entry(safe_key.clone()).or_insert(RawExternalAuthor {
                external_key: safe_key,
                display_name: safe_name,
                email,
            });
        }
    }
}

fn split_name_and_email(raw: &str) -> Option<(String, Option<String>)> {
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

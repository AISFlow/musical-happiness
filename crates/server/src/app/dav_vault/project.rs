//! Per-container-kind tree projection helpers for `/dav/vault/**`.

use std::collections::{HashMap, HashSet};

use fvoci_model::journal::journal_entry_recorded_at;
use fvoci_model::{
    Block, BlockType, ContainerKind, PAGE_ORDER_FIELD, TripSectionKind, note_fields,
};

use super::VaultWorkspace;
use super::tree::{VaultFolderEntry, VaultFolderKind, VaultNoteEntry};
use crate::app::body_markdown::ATTACHMENTS_FOLDER;
use crate::app::export_markdown::layout::journal_entry_stem;
use crate::app::export_markdown::names::{Folder, name_of};

/// Reserved names inside every container root so no `.md` note or subfolder collides with
/// the built-in `attachments/` collection.
pub(super) const CONTAINER_RESERVED: [&str; 2] = [ATTACHMENTS_FOLDER, "attachments.md"];

/// The file name a note titled `title` is listed by, unless another in its folder has it.
///
/// `None` for a card or a note of a trip: its number, which is its own, begins the name. So
/// does its moment that of a journal's entry, which is known of one that is there (`entry`).
pub(super) fn note_name(kind: ContainerKind, title: &str, entry: Option<&Block>) -> Option<String> {
    let stem = match kind {
        ContainerKind::Wiki => name_of(title, "page"),
        ContainerKind::Course => name_of(title, "unit"),
        ContainerKind::Journal => journal_entry_stem(journal_entry_recorded_at(entry?), title),
        ContainerKind::Board | ContainerKind::Trip | ContainerKind::Diary => return None,
    };
    Some(format!("{stem}.md"))
}

/// The name a folder titled `title` is listed by, unless another item beside it has it.
pub(super) fn folder_name(kind: &VaultFolderKind, title: &str) -> String {
    match kind {
        VaultFolderKind::Attachments => ATTACHMENTS_FOLDER.to_owned(),
        VaultFolderKind::WikiPageFolder { .. } => name_of(title, "page"),
        VaultFolderKind::CourseChapter { .. } => name_of(title, "chapter"),
    }
}

pub(super) fn project_wiki(
    root: &[String],
    blocks: &[Block],
    vault: &VaultWorkspace,
) -> (Vec<VaultFolderEntry>, Vec<VaultNoteEntry>) {
    let pages: Vec<&Block> = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Page)
        .collect();
    let below = build_children_map(&pages);
    let mut folders_map: HashMap<Vec<String>, Folder> =
        HashMap::from([(Vec::new(), Folder::reserving(&CONTAINER_RESERVED))]);
    let mut reached = HashSet::new();
    let mut out_folders = Vec::new();
    let mut out_notes = Vec::new();
    let top = below.get("").map_or_default(Vec::clone);
    let mut walk: Vec<(&Block, Vec<String>)> = top
        .into_iter()
        .rev()
        .map(|node| (node, Vec::new()))
        .collect();
    while let Some((node, rel_dir)) = walk.pop() {
        if !reached.insert(node.id.as_str()) {
            continue;
        }
        let children = below.get(node.id.as_str());
        let expose_dir = children.is_some()
            || vault
                .runtime()
                .has_empty_wiki_dir(&vault.org_id, &vault.workspace_id, &node.id);
        let extensions: &[&str] = if expose_dir { &[".md", ""] } else { &[".md"] };
        let stem = folders_map
            .entry(rel_dir.clone())
            .or_default()
            .take_stem(&name_of(&node.title, "page"), extensions);
        let file_name = format!("{stem}.md");
        let mut note_rel = rel_dir.clone();
        note_rel.push(file_name.clone());
        let mut full_folder = root.to_vec();
        full_folder.extend(rel_dir.iter().cloned());
        out_notes.push(VaultNoteEntry {
            block: node.clone(),
            folder: full_folder,
            name: file_name,
            title: node.title.clone(),
            rel_path: note_rel,
        });
        if expose_dir {
            let mut inner_rel = rel_dir.clone();
            inner_rel.push(stem.clone());
            out_folders.push(VaultFolderEntry {
                rel_path: inner_rel.clone(),
                name: stem,
                kind: VaultFolderKind::WikiPageFolder {
                    page_id: node.id.clone(),
                },
                created_at: node.created_at,
                updated_at: node.updated_at,
            });
            if let Some(children) = children {
                walk.extend(
                    children
                        .iter()
                        .rev()
                        .map(|child| (*child, inner_rel.clone())),
                );
            }
        }
    }
    append_unreached_notes(root, &pages, &reached, &mut folders_map, &mut out_notes);
    (out_folders, out_notes)
}

pub(super) fn project_course(
    root: &[String],
    blocks: &[Block],
) -> (Vec<VaultFolderEntry>, Vec<VaultNoteEntry>) {
    let nodes: Vec<&Block> = blocks
        .iter()
        .filter(|b| matches!(b.block_type, BlockType::Chapter | BlockType::Unit))
        .collect();
    let below = build_children_map(&nodes);
    let mut folders_map: HashMap<Vec<String>, Folder> =
        HashMap::from([(Vec::new(), Folder::reserving(&CONTAINER_RESERVED))]);
    let mut reached = HashSet::new();
    let mut out_folders = Vec::new();
    let mut out_notes = Vec::new();
    let top = below.get("").map_or_default(Vec::clone);
    let mut walk: Vec<(&Block, Vec<String>)> = top
        .into_iter()
        .rev()
        .map(|node| (node, Vec::new()))
        .collect();
    while let Some((node, rel_dir)) = walk.pop() {
        if !reached.insert(node.id.as_str()) {
            continue;
        }
        if node.block_type == BlockType::Chapter {
            let stem = folders_map
                .entry(rel_dir.clone())
                .or_default()
                .take_stem(&name_of(&node.title, "chapter"), &[""]);
            let mut inner_rel = rel_dir;
            inner_rel.push(stem.clone());
            out_folders.push(VaultFolderEntry {
                rel_path: inner_rel.clone(),
                name: stem,
                kind: VaultFolderKind::CourseChapter {
                    chapter_id: node.id.clone(),
                },
                created_at: node.created_at,
                updated_at: node.updated_at,
            });
            if let Some(children) = below.get(node.id.as_str()) {
                walk.extend(
                    children
                        .iter()
                        .rev()
                        .map(|child| (*child, inner_rel.clone())),
                );
            }
        } else {
            let file_name = folders_map
                .entry(rel_dir.clone())
                .or_default()
                .take(&name_of(&node.title, "unit"), ".md");
            let mut note_rel = rel_dir.clone();
            note_rel.push(file_name.clone());
            let mut full_folder = root.to_vec();
            full_folder.extend(rel_dir.iter().cloned());
            out_notes.push(VaultNoteEntry {
                block: node.clone(),
                folder: full_folder,
                name: file_name,
                title: node.title.clone(),
                rel_path: note_rel,
            });
        }
    }
    append_unreached_notes(root, &nodes, &reached, &mut folders_map, &mut out_notes);
    (out_folders, out_notes)
}

pub(super) fn project_trip(root: &[String], blocks: &[Block]) -> Vec<VaultNoteEntry> {
    let mut notes: Vec<&Block> = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::Page && b.parent_id.is_empty())
        .collect();
    notes.sort_by(|a, b| {
        (field_str(a, PAGE_ORDER_FIELD), a.id.as_str())
            .cmp(&(field_str(b, PAGE_ORDER_FIELD), b.id.as_str()))
    });
    let mut names = Folder::reserving(&CONTAINER_RESERVED);
    let mut day_num = 0_u32;
    notes
        .into_iter()
        .enumerate()
        .map(|(index, note)| {
            let idx = index + 1;
            let (section, day_date) = note_fields(&note.fields);
            if section == TripSectionKind::Day {
                day_num += 1;
            }
            let stem = trip_note_stem(idx, &note.title, section, day_date.as_deref(), day_num);
            let file_name = names.take(&stem, ".md");
            let title = if note.title.trim().is_empty() {
                stem
            } else {
                note.title.clone()
            };
            VaultNoteEntry {
                block: note.clone(),
                folder: root.to_vec(),
                name: file_name.clone(),
                title,
                rel_path: vec![file_name],
            }
        })
        .collect()
}

fn trip_note_stem(
    index: usize,
    title: &str,
    section: TripSectionKind,
    day_date: Option<&str>,
    day_num: u32,
) -> String {
    let trimmed = title.trim();
    if !trimmed.is_empty() {
        let clean = name_of(trimmed, "note");
        return match day_date {
            Some(day) if !clean.starts_with(day) => format!("{index:02}-{day}-{clean}"),
            _ => format!("{index:02}-{clean}"),
        };
    }
    match section {
        TripSectionKind::Overview => format!("{index:02}-Overview"),
        TripSectionKind::PlanB => format!("{index:02}-Plan-B"),
        TripSectionKind::Day => match day_date {
            Some(day) => format!("{index:02}-{day}-Day-{day_num}"),
            None => format!("{index:02}-Day-{day_num}"),
        },
    }
}

pub(super) fn project_journal(root: &[String], blocks: &[Block]) -> Vec<VaultNoteEntry> {
    let mut items: Vec<(i64, &Block)> = blocks
        .iter()
        .filter(|b| b.block_type == BlockType::JournalEntry)
        .map(|entry| (journal_entry_recorded_at(entry), entry))
        .collect();
    items.sort_by_key(|(recorded_at, entry)| (*recorded_at, entry.id.as_str()));
    let mut names = Folder::reserving(&CONTAINER_RESERVED);
    items
        .into_iter()
        .map(|(recorded_at, entry)| {
            let stem = journal_entry_stem(recorded_at, &entry.title);
            let file_name = names.take(&stem, ".md");
            let title = if entry.title.trim().is_empty() {
                stem
            } else {
                entry.title.clone()
            };
            VaultNoteEntry {
                block: entry.clone(),
                folder: root.to_vec(),
                name: file_name.clone(),
                title,
                rel_path: vec![file_name],
            }
        })
        .collect()
}

pub(super) fn project_board(root: &[String], blocks: &[Block]) -> Vec<VaultNoteEntry> {
    let mut cards: Vec<&Block> = blocks.iter().filter(|b| b.takes_number()).collect();
    cards.sort_by_key(|card| (card.shown_number(), card.id.as_str()));
    let mut names = Folder::reserving(&CONTAINER_RESERVED);
    cards
        .into_iter()
        .map(|card| {
            let title_part = name_of(&card.title, "card");
            let stem = match card.shown_number() {
                Some(number) => format!("{number}-{title_part}"),
                None => title_part,
            };
            let file_name = names.take(&stem, ".md");
            VaultNoteEntry {
                block: card.clone(),
                folder: root.to_vec(),
                name: file_name.clone(),
                title: card.title.clone(),
                rel_path: vec![file_name],
            }
        })
        .collect()
}

fn build_children_map<'a>(nodes: &[&'a Block]) -> HashMap<&'a str, Vec<&'a Block>> {
    let ids: HashSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let mut below: HashMap<&str, Vec<&Block>> = HashMap::new();
    for &node in nodes {
        let parent = node.parent_id.as_str();
        let parent = if ids.contains(parent) && parent != node.id {
            parent
        } else {
            ""
        };
        below.entry(parent).or_default().push(node);
    }
    for siblings in below.values_mut() {
        siblings.sort_by(|a, b| {
            (field_str(a, PAGE_ORDER_FIELD), a.id.as_str())
                .cmp(&(field_str(b, PAGE_ORDER_FIELD), b.id.as_str()))
        });
    }
    below
}

fn append_unreached_notes(
    root: &[String],
    nodes: &[&Block],
    reached: &HashSet<&str>,
    folders_map: &mut HashMap<Vec<String>, Folder>,
    out_notes: &mut Vec<VaultNoteEntry>,
) {
    let root_names = folders_map.entry(Vec::new()).or_default();
    for &node in nodes {
        if reached.contains(node.id.as_str()) || node.block_type == BlockType::Chapter {
            continue;
        }
        let fallback = if node.block_type == BlockType::Unit {
            "unit"
        } else {
            "page"
        };
        let file_name = root_names.take(&name_of(&node.title, fallback), ".md");
        out_notes.push(VaultNoteEntry {
            block: node.clone(),
            folder: root.to_vec(),
            name: file_name.clone(),
            title: node.title.clone(),
            rel_path: vec![file_name],
        });
    }
}

fn field_str<'a>(block: &'a Block, field: &str) -> &'a str {
    block
        .fields
        .get(field)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
}

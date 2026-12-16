//! Where each page, card, unit and entry of an export of Markdown files goes: a folder
//! of the container's name, and in it a wiki's tree (a page with pages below it has a
//! folder of its name beside its file), a board's cards in `cards/` by number, a course's
//! chapters as folders of their units, and a diary's entries in `entries/` by day. What
//! a body names is written where the export put it (`Exported`).

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Block, BlockType, ContainerKind, ENTRY_DATE_FIELD, PAGE_ORDER_FIELD, TripSectionKind,
    note_fields,
};
use serde_json::Value;

use super::names::{Folder, name_of};
use crate::app::body_markdown::ATTACHMENTS_FOLDER;
use crate::app::trip_exports::file_label;

/// The folder at the top of an export that holds the files its bodies show.
pub(super) const FILES_FOLDER: &str = ATTACHMENTS_FOLDER;

/// A file of the export: what it is of, and where it goes.
#[derive(Debug)]
pub(super) struct Placed<'a> {
    pub(super) block: &'a Block,
    /// Its folders, from the root of the export.
    pub(super) folder: Vec<String>,
    /// Its name in its folder, `.md` with it.
    pub(super) name: String,
    /// What its heading says.
    pub(super) title: String,
}

impl Placed<'_> {
    /// Its folders and its name, from the root of the export.
    pub(super) fn path(&self) -> Vec<String> {
        let mut path = self.folder.clone();
        path.push(self.name.clone());
        path
    }
}

/// The files of the blocks of a container of `kind`, below `root`: in the order they are
/// written, each a name of its own in its folder. Comments, views, attachments, a
/// board's templates and a chapter (a folder) have none.
pub(super) fn layout<'a>(
    kind: ContainerKind,
    container_title: &str,
    root: &[String],
    blocks: &'a [Block],
    files_folder: &str,
) -> Vec<Placed<'a>> {
    match kind {
        ContainerKind::Board => cards(root, blocks),
        ContainerKind::Wiki => tree(root, blocks, &[BlockType::Page], files_folder),
        ContainerKind::Course => tree(
            root,
            blocks,
            &[BlockType::Chapter, BlockType::Unit],
            files_folder,
        ),
        ContainerKind::Diary => entries(root, blocks),
        ContainerKind::Journal => journal_entries(root, blocks),
        ContainerKind::Trip => trip_notes(container_title, root, blocks, files_folder),
    }
}

/// A trip's top-level notes (`BlockType::Page` with empty `parent_id`), ordered by
/// `(order, id)`, with deterministic names reserving `files_folder`.
fn trip_notes<'a>(
    trip_title: &str,
    root: &[String],
    blocks: &'a [Block],
    files_folder: &str,
) -> Vec<Placed<'a>> {
    let mut notes: Vec<&Block> = blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Page && block.parent_id.is_empty())
        .collect();
    notes.sort_by(|one, other| {
        (text(one, PAGE_ORDER_FIELD), one.id.as_str())
            .cmp(&(text(other, PAGE_ORDER_FIELD), other.id.as_str()))
    });
    let mut names = Folder::reserving(&[files_folder]);
    let mut days = 0_u32;
    notes
        .into_iter()
        .map(|note| {
            let (section, day) = note_fields(&note.fields);
            if section == TripSectionKind::Day {
                days += 1;
            }
            let label = file_label(trip_title, &note.title, section, day.as_deref(), days);
            let stem = name_of(&label, "note");
            Placed {
                block: note,
                folder: root.to_vec(),
                name: names.take(&stem, ".md"),
                title: label,
            }
        })
        .collect()
}

/// A board's cards, templates aside, in `cards/` by number: `12-Title.md`.
fn cards<'a>(root: &[String], blocks: &'a [Block]) -> Vec<Placed<'a>> {
    let mut cards: Vec<&Block> = blocks.iter().filter(|block| block.takes_number()).collect();
    cards.sort_by_key(|card| (card.shown_number(), card.id.as_str()));
    let folder = with(root, "cards");
    let mut names = Folder::default();
    cards
        .into_iter()
        .map(|card| {
            let title = name_of(&card.title, "card");
            let stem = match card.shown_number() {
                Some(number) => format!("{number}-{title}"),
                None => title,
            };
            Placed {
                block: card,
                folder: folder.clone(),
                name: names.take(&stem, ".md"),
                title: card.title.clone(),
            }
        })
        .collect()
}

/// A diary's entries in `entries/`, by day: `2026-11-28.md`.
fn entries<'a>(root: &[String], blocks: &'a [Block]) -> Vec<Placed<'a>> {
    let mut entries: Vec<(&str, &Block)> = blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Entry)
        .map(|entry| (text(entry, ENTRY_DATE_FIELD), entry))
        .collect();
    entries.sort_by_key(|(date, entry)| (*date, entry.id.as_str()));
    let folder = with(root, "entries");
    let mut names = Folder::default();
    entries
        .into_iter()
        .map(|(date, entry)| Placed {
            block: entry,
            folder: folder.clone(),
            name: names.take(&name_of(date, "entry"), ".md"),
            title: if entry.title.is_empty() {
                date.to_owned()
            } else {
                entry.title.clone()
            },
        })
        .collect()
}

/// The start of the file name of a journal entry recorded at `recorded_at`: its day and
/// minute in UTC (`2026-12-08-0930`), or `entry` for a moment no calendar has.
fn recorded_stamp(recorded_at: i64) -> String {
    jiff::Timestamp::from_millisecond(recorded_at).map_or_else(
        |_| "entry".to_owned(),
        |ts| {
            let dt = jiff::tz::TimeZone::UTC.to_datetime(ts);
            format!(
                "{:04}-{:02}-{:02}-{:02}{:02}",
                dt.year(),
                dt.month(),
                dt.day(),
                dt.hour(),
                dt.minute()
            )
        },
    )
}

/// What the file of a journal entry titled `title`, recorded at `recorded_at`, is named
/// before it is made one of its own in its folder: the moment, then the title as a link
/// may name it ([`name_of`]); the moment alone for an entry of no title.
pub(in crate::app) fn journal_entry_stem(recorded_at: i64, title: &str) -> String {
    let stamp = recorded_stamp(recorded_at);
    if title.trim().is_empty() {
        stamp
    } else {
        format!("{stamp}-{}", name_of(title, "entry"))
    }
}

/// A journal's entries in `entries/`, ordered chronologically by `(recordedAt, id)`.
fn journal_entries<'a>(root: &[String], blocks: &'a [Block]) -> Vec<Placed<'a>> {
    let mut items: Vec<(i64, &Block)> = blocks
        .iter()
        .filter(|block| block.block_type == BlockType::JournalEntry)
        .map(|entry| {
            (
                fvoci_model::journal::journal_entry_recorded_at(entry),
                entry,
            )
        })
        .collect();
    items.sort_by_key(|(recorded_at, entry)| (*recorded_at, entry.id.as_str()));
    let folder = with(root, "entries");
    let mut names = Folder::default();
    items
        .into_iter()
        .map(|(recorded_at, entry)| {
            let stem = journal_entry_stem(recorded_at, &entry.title);
            Placed {
                block: entry,
                folder: folder.clone(),
                name: names.take(&stem, ".md"),
                title: if entry.title.is_empty() {
                    recorded_stamp(recorded_at)
                } else {
                    entry.title.clone()
                },
            }
        })
        .collect()
}

/// A tree of `types` by `parent_id`, siblings by their order, each before those below
/// it: a file in the folder of its parent, and a folder of the same name beside it for
/// those below it; a chapter has its folder alone. A block whose parent is not of the
/// tree, or that no walk from the top reaches (a loop of parents), is put at the top.
fn tree<'a>(
    root: &[String],
    blocks: &'a [Block],
    types: &[BlockType],
    files_folder: &str,
) -> Vec<Placed<'a>> {
    let nodes: Vec<&Block> = blocks
        .iter()
        .filter(|block| types.contains(&block.block_type))
        .collect();
    let ids: HashSet<&str> = nodes.iter().map(|node| node.id.as_str()).collect();
    let mut below: HashMap<&str, Vec<&Block>> = HashMap::new();
    for node in &nodes {
        let parent = node.parent_id.as_str();
        let parent = if ids.contains(parent) && parent != node.id {
            parent
        } else {
            ""
        };
        below.entry(parent).or_default().push(node);
    }
    for siblings in below.values_mut() {
        siblings.sort_by(|one, other| {
            (text(one, PAGE_ORDER_FIELD), one.id.as_str())
                .cmp(&(text(other, PAGE_ORDER_FIELD), other.id.as_str()))
        });
    }
    let mut placed = Vec::new();
    // The top holds the export's `files_folder/` too: a page or a chapter there is not called so.
    let mut folders: HashMap<Vec<String>, Folder> =
        HashMap::from([(root.to_vec(), Folder::reserving(&[files_folder]))]);
    let mut reached = HashSet::new();
    let top = below.get("").map_or_default(Vec::clone);
    let mut walk: Vec<(&Block, Vec<String>)> = top
        .into_iter()
        .rev()
        .map(|node| (node, root.to_vec()))
        .collect();
    while let Some((node, folder)) = walk.pop() {
        if !reached.insert(node.id.as_str()) {
            continue;
        }
        let chapter = node.block_type == BlockType::Chapter;
        let children = below.get(node.id.as_str());
        // What the node takes in its folder: a chapter its folder, a page its file and,
        // with pages below it, the folder of them beside it.
        let extensions: &[&str] = match (chapter, children.is_some()) {
            (true, _) => &[""],
            (false, true) => &[".md", ""],
            (false, false) => &[".md"],
        };
        let title = name_of(&node.title, fallback(node.block_type));
        let stem = folders
            .entry(folder.clone())
            .or_default()
            .take_stem(&title, extensions);
        let name = if chapter {
            stem.clone()
        } else {
            format!("{stem}.md")
        };
        let inner = with(&folder, &stem);
        if let Some(children) = children {
            walk.extend(children.iter().rev().map(|child| (*child, inner.clone())));
        }
        if !chapter {
            placed.push(Placed {
                block: node,
                folder,
                name,
                title: node.title.clone(),
            });
        }
    }
    let names = folders.entry(root.to_vec()).or_default();
    for node in nodes {
        if reached.contains(node.id.as_str()) || node.block_type == BlockType::Chapter {
            continue;
        }
        placed.push(Placed {
            block: node,
            folder: root.to_vec(),
            name: names.take(&name_of(&node.title, fallback(node.block_type)), ".md"),
            title: node.title.clone(),
        });
    }
    placed
}

/// What a file is called whose title gives no name.
fn fallback(block_type: BlockType) -> &'static str {
    match block_type {
        BlockType::Unit => "unit",
        BlockType::Chapter => "chapter",
        _ => "page",
    }
}

/// `folder` with one more folder in it.
fn with(folder: &[String], name: &str) -> Vec<String> {
    let mut path = folder.to_vec();
    path.push(name.to_owned());
    path
}

/// The text of a field of a block; empty for none.
fn text<'a>(block: &'a Block, field: &str) -> &'a str {
    block
        .fields
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use fvoci_model::{Block, BlockType, ContainerKind};
    use serde_json::json;

    use super::{FILES_FOLDER, layout};

    fn block(id: &str, block_type: BlockType, parent_id: &str, title: &str, order: &str) -> Block {
        Block {
            id: id.to_owned(),
            block_type,
            parent_id: parent_id.to_owned(),
            title: title.to_owned(),
            fields: json!({"order": order})
                .as_object()
                .cloned()
                .unwrap_or_default(),
            ..Block::default()
        }
    }

    fn paths(kind: ContainerKind, blocks: &[Block]) -> Vec<String> {
        layout(kind, "Root", &["Root".to_owned()], blocks, FILES_FOLDER)
            .iter()
            .map(|placed| placed.path().join("/"))
            .collect()
    }

    #[test]
    fn a_wiki_is_a_tree_of_folders_beside_their_pages() {
        let blocks = [
            block("b", BlockType::Page, "", "Second", "b"),
            block("a", BlockType::Page, "", "First", "a"),
            block("c", BlockType::Page, "a", "Child", "a"),
            block("d", BlockType::Page, "a", "child", "b"),
            block("e", BlockType::Comment, "a", "", ""),
            block("f", BlockType::Page, "g", "Loop", "a"),
            block("g", BlockType::Page, "f", "Back", "a"),
        ];
        assert_eq!(
            paths(ContainerKind::Wiki, &blocks),
            [
                "Root/First.md",
                "Root/First/Child.md",
                "Root/First/child (2).md",
                "Root/Second.md",
                "Root/Loop.md",
                "Root/Back.md",
            ]
        );
    }

    #[test]
    fn no_folder_is_called_as_a_file_beside_it_nor_as_the_files_of_the_export() {
        let blocks = [
            block("a", BlockType::Page, "", "Plan", "a"),
            block("b", BlockType::Page, "a", "Step", "a"),
            block("c", BlockType::Page, "", "Plan.md", "b"),
            block("d", BlockType::Page, "c", "Sub", "a"),
            block("e", BlockType::Page, "", "Attachments", "c"),
            block("f", BlockType::Page, "e", "notes", "a"),
            block("g", BlockType::Page, "", "attachments", "d"),
        ];
        assert_eq!(
            paths(ContainerKind::Wiki, &blocks),
            [
                "Root/Plan.md",
                "Root/Plan/Step.md",
                "Root/Plan.md (2).md",
                "Root/Plan.md (2)/Sub.md",
                "Root/Attachments (2).md",
                "Root/Attachments (2)/notes.md",
                "Root/attachments.md",
            ]
        );
        let course = [
            block("ch", BlockType::Chapter, "", "attachments", "a"),
            block("u", BlockType::Unit, "ch", "One", "a"),
        ];
        assert_eq!(
            paths(ContainerKind::Course, &course),
            ["Root/attachments (2)/One.md"]
        );
    }

    #[test]
    fn a_trip_places_top_level_notes_in_order() {
        use fvoci_model::{TRIP_DAY_DATE_FIELD, TRIP_SECTION_FIELD};
        let mut day_one = block("d1", BlockType::Page, "", "", "b");
        day_one
            .fields
            .insert(TRIP_SECTION_FIELD.into(), json!("day"));
        day_one
            .fields
            .insert(TRIP_DAY_DATE_FIELD.into(), json!("2026-07-10"));
        let mut day_two = block("d2", BlockType::Page, "", "", "c");
        day_two
            .fields
            .insert(TRIP_SECTION_FIELD.into(), json!("day"));
        let blocks = [
            block("n2", BlockType::Page, "", "Flights", "a"),
            day_one,
            day_two,
            block("nested", BlockType::Page, "n2", "Ignored child", "a"),
            block("c1", BlockType::Comment, "n2", "", ""),
        ];
        assert_eq!(
            paths(ContainerKind::Trip, &blocks),
            [
                "Root/Flights.md",
                "Root/Root · 2026-07-10.md",
                "Root/Root · _2.md",
            ]
        );
        // Unsanitized container title is preserved in `Placed::title` while sanitized in `name`.
        let placed = layout(
            ContainerKind::Trip,
            "Osaka: 2026 / #1",
            &["Osaka_ 2026 _ _1".to_owned()],
            &blocks,
            FILES_FOLDER,
        );
        assert_eq!(placed[1].title, "Osaka: 2026 / #1 · 2026-07-10");
        assert_eq!(placed[1].name, "Osaka_ 2026 _ _1 · 2026-07-10.md");
    }

    #[test]
    fn a_course_has_its_chapters_as_folders_and_a_board_its_cards_by_number() {
        let course = [
            block("u2", BlockType::Unit, "", "Alone", "b"),
            block("ch", BlockType::Chapter, "", "Basics", "a"),
            block("u1", BlockType::Unit, "ch", "One: start", "a"),
        ];
        assert_eq!(
            paths(ContainerKind::Course, &course),
            ["Root/Basics/One_ start.md", "Root/Alone.md"]
        );
        let mut first = block("x", BlockType::Card, "", "Plan", "");
        first.number = Some(2);
        let mut second = block("y", BlockType::Card, "", "", "");
        second.number = Some(1);
        let mut template = block("z", BlockType::Card, "", "Template", "");
        template.mark_template();
        assert_eq!(
            paths(ContainerKind::Board, &[first, second, template]),
            ["Root/cards/1-card.md", "Root/cards/2-Plan.md"]
        );
    }
}

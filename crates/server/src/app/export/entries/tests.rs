use fvoci_model::{ATTACHMENT_FILE_FIELD, BlockType, Body, JsonMap, is_file_id, new_id};
use serde_json::json;

use super::*;

fn attachment(file: &str) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(ATTACHMENT_FILE_FIELD.to_owned(), json!(file));
    Block {
        id: new_id(),
        block_type: BlockType::Attachment,
        fields,
        ..Block::default()
    }
}

fn card_showing(files: &[&str]) -> Block {
    let nodes: Vec<_> = files
        .iter()
        .map(|file| json!({"type": "image", "attrs": {"fileId": file}}))
        .collect();
    let body: Body =
        serde_json::from_value(json!({"type": "doc", "content": nodes})).expect("a body");
    Block {
        id: new_id(),
        block_type: BlockType::Card,
        body: Some(body),
        ..Block::default()
    }
}

/// What a database kept from before an entry had to be a name every system takes: each is
/// written under its projection, one of its own whatever the case of its letters, and a
/// name fvoci makes now is its own entry as it is.
#[test]
fn every_file_has_an_entry_of_its_own_that_every_system_takes() {
    let stored = [
        "AbCdEf.pdf",
        "report.",
        "notes ",
        "NUL.pdf",
        "a:b.pdf",
        "a_b.pdf",
        "A_B.PDF",
        "container.jsonl.",
        "tab\there.txt",
        "\u{3000}..",
        "\u{a0} .",
    ];
    let blocks: Vec<Block> = stored.iter().map(|file| attachment(file)).collect();
    let entries = Entries::of(&blocks);
    let got: Vec<(&str, &str)> = entries.iter().collect();
    assert_eq!(
        got,
        [
            ("AbCdEf.pdf", "AbCdEf.pdf"),
            ("report.", "report"),
            ("notes ", "notes"),
            ("NUL.pdf", "_NUL.pdf"),
            ("a:b.pdf", "a_b-3.pdf"),
            ("a_b.pdf", "a_b-2.pdf"),
            ("A_B.PDF", "A_B.PDF"),
            ("container.jsonl.", "container-2.jsonl"),
            ("tab\there.txt", "tab_here.txt"),
            ("\u{3000}..", "_-2"),
            ("\u{a0} .", "_"),
        ],
        "in the order the blocks show them"
    );
    let mut seen = HashSet::from(["container.jsonl".to_owned()]);
    for (stored, entry) in entries.iter() {
        assert!(is_portable_path(entry), "{entry:?}");
        assert!(seen.insert(entry.to_lowercase()), "{entry:?} once");
        // A body shows a file of such a name only, and its entry is one too.
        assert!(
            !is_file_id(stored) || is_file_id(entry),
            "{stored:?}: {entry:?}"
        );
    }
}

#[test]
fn the_blocks_name_the_entries() {
    let mut blocks = vec![
        attachment("report."),
        attachment("AbCdEf.pdf"),
        card_showing(&["NUL.pdf", "AbCdEf.pdf"]),
        attachment("a:b.pdf"),
    ];
    let mut ignored = attachment("ignored.pdf");
    ignored.fields.remove(ATTACHMENT_FILE_FIELD);
    ignored
        .fields
        .insert("attachmentId".to_owned(), json!("ignored.pdf"));
    blocks.push(ignored);
    let entries = Entries::of(&blocks);
    entries.point(&mut blocks);
    let shown: Vec<Vec<String>> = blocks.iter().map(Block::shown_files).collect();
    assert_eq!(
        shown,
        [
            vec!["report".to_owned()],
            vec!["AbCdEf.pdf".to_owned()],
            vec!["_NUL.pdf".to_owned(), "AbCdEf.pdf".to_owned()],
            vec!["a_b.pdf".to_owned()],
            vec![],
        ]
    );
    assert_eq!(
        blocks[4].fields.get("attachmentId"),
        Some(&serde_json::json!("ignored.pdf")),
        "retired attachmentId is ignored and untouched"
    );
    let names = BTreeMap::from([("report.".to_owned(), "report.".to_owned())]);
    assert_eq!(
        entries.keyed(names),
        BTreeMap::from([("report".to_owned(), "report.".to_owned())]),
        "fileNames by entry, the name uploaded as it was"
    );
}

#[test]
fn a_numbered_name_keeps_to_the_longest_a_name_may_be() {
    let long = format!("{}.pdf", "가".repeat(83));
    let projected = format!("{}:", "가".repeat(84));
    let blocks = [
        attachment(&long),
        attachment(&format!("{long}.")),
        attachment(&projected),
        // What follows the last dot is no extension past 16 letters: it is cut as the stem.
        attachment(&format!("A.{}", "b".repeat(253))),
        attachment(&format!("a.{}", "b".repeat(253))),
    ];
    let entries = Entries::of(&blocks);
    for (stored, entry) in entries.iter() {
        assert!(is_portable_path(entry), "{stored:?}: {entry:?}");
        assert!(entry.len() <= MAX_FILENAME_BYTES, "{entry:?}");
    }
    assert!(
        entries.entry(&format!("{long}.")).ends_with("-2.pdf"),
        "{:?}",
        entries.entry(&format!("{long}."))
    );
}

/// A body shows a file by a name of at most 100 bytes (`is_file_id`), and an import reads
/// the body again: the entry of such a name, projected or numbered, keeps to them.
#[test]
fn the_entry_of_a_name_a_body_shows_is_one_a_body_may_show() {
    let longest = "a".repeat(FILE_ID_BYTES);
    assert!(is_file_id(&longest) && !is_file_id(&format!("{longest}a")));
    let device = format!("NUL.{}", "a".repeat(96));
    let upper = format!("{}.png", "A".repeat(96));
    let lower = format!("{}.png", "a".repeat(96));
    // Past 16 letters what follows the last dot is no extension a cut keeps, but such a name
    // is numbered before that dot all the same, and cut at its end.
    let suffix = |head: &str, letters: usize| format!("{head}.{}", "b".repeat(letters));
    let shown = [
        device.clone(),
        upper.clone(),
        lower.clone(),
        suffix("A", 20),
        suffix("a", 20),
        suffix("A", 98),
        suffix("a", 98),
    ];
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();
    let entries = Entries::of(&[card_showing(&shown)]);
    let got: Vec<(&str, &str)> = entries.iter().collect();
    assert_eq!(
        got,
        [
            (device.as_str(), format!("_NUL.{}", "a".repeat(95)).as_str()),
            (upper.as_str(), upper.as_str()),
            (lower.as_str(), format!("{}-2.png", "a".repeat(94)).as_str()),
            (suffix("A", 20).as_str(), suffix("A", 20).as_str()),
            (suffix("a", 20).as_str(), suffix("a-2", 20).as_str()),
            (suffix("A", 98).as_str(), suffix("A", 98).as_str()),
            (suffix("a", 98).as_str(), suffix("a-2", 96).as_str()),
        ]
    );
    for (stored, entry) in entries.iter() {
        assert!(is_file_id(stored), "{stored:?}");
        assert!(is_file_id(entry) && is_portable_path(entry), "{entry:?}");
    }
}

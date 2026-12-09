use serde_json::json;

use super::*;
use crate::BodyChange;

#[test]
fn journal_tags_are_normalized_deduplicated_and_bounded() {
    let new = NewJournalEntry {
        title: "  PCR Run #4 ".to_owned(),
        recorded_at: Some(1_765_000_000_000),
        tags: vec![
            " #Lab ".to_owned(),
            "lab".to_owned(),
            "RNA   Seq".to_owned(),
            "##wet-lab".to_owned(),
        ],
        body: None,
    };
    let checked = new.check_request(1_765_000_000_000).expect("valid entry");
    assert_eq!(checked.tags, vec!["lab", "rna seq", "wet-lab"]);
    assert_eq!(checked.recorded_at, 1_765_000_000_000);

    let too_many = NewJournalEntry {
        tags: (0..=JOURNAL_ENTRY_MAX_TAGS)
            .map(|i| format!("tag-{i}"))
            .collect(),
        ..NewJournalEntry::default()
    };
    let err = too_many
        .check_request(1_765_000_000_000)
        .expect_err("over 10 tags refused");
    assert!(err.iter().any(|r| r.pointer == "/tags"));

    let too_long_tag = NewJournalEntry {
        tags: vec!["가".repeat(JOURNAL_ENTRY_TAG_MAX_CHARS + 1)],
        ..NewJournalEntry::default()
    };
    let err = too_long_tag
        .check_request(1_765_000_000_000)
        .expect_err("over 40 chars refused");
    assert!(err.iter().any(|r| r.pointer == "/tags/0"));

    let blank_tag = NewJournalEntry {
        tags: vec!["###   ".to_owned()],
        ..NewJournalEntry::default()
    };
    assert!(blank_tag.check_request(1_765_000_000_000).is_err());
}

#[test]
fn a_list_of_tags_too_long_to_read_is_refused_unread() {
    // A list of a million distinct tags is refused as one refusal, before any is
    // normalized or compared; deduplicating it first took time of the square of it.
    let flood = NewJournalEntry {
        tags: (0..1_000_000).map(|i| format!("t{i}")).collect(),
        ..NewJournalEntry::default()
    };
    let err = flood
        .check_request(1_765_000_000_000)
        .expect_err("a million tags refused");
    let pointers: Vec<&str> = err.iter().map(|r| r.pointer.as_str()).collect();
    assert_eq!(pointers, ["/tags"], "{err}");

    // Within what may be sent, duplicates still collapse to one tag.
    let repeated = NewJournalEntry {
        tags: vec!["#Lab".to_owned(); 4 * JOURNAL_ENTRY_MAX_TAGS],
        ..NewJournalEntry::default()
    };
    let checked = repeated
        .check_request(1_765_000_000_000)
        .expect("duplicates collapse");
    assert_eq!(checked.tags, ["lab"]);
    let one_more = NewJournalEntry {
        tags: vec!["lab".to_owned(); 4 * JOURNAL_ENTRY_MAX_TAGS + 1],
        ..NewJournalEntry::default()
    };
    assert!(one_more.check_request(1_765_000_000_000).is_err());

    // A sent tag of megabytes is refused at its place, unnormalized.
    let huge = NewJournalEntry {
        tags: vec!["lab".to_owned(), "a".repeat(12 << 20)],
        ..NewJournalEntry::default()
    };
    let err = huge
        .check_request(1_765_000_000_000)
        .expect_err("a huge tag refused");
    let pointers: Vec<&str> = err.iter().map(|r| r.pointer.as_str()).collect();
    assert_eq!(pointers, ["/tags/1"], "{err}");

    // A tag of 40 syllables sent decomposed (NFD, 360 bytes) is 40 characters once
    // composed, and is taken.
    let syllables = "한".repeat(JOURNAL_ENTRY_TAG_MAX_CHARS);
    let decomposed = NewJournalEntry {
        tags: vec![format!("#  {}", syllables.nfd().collect::<String>())],
        ..NewJournalEntry::default()
    };
    let checked = decomposed
        .check_request(1_765_000_000_000)
        .expect("a decomposed tag of 40 syllables is taken");
    assert_eq!(checked.tags, [syllables]);
}

#[test]
fn a_normalized_tag_is_its_own_normal_form_and_is_stored() {
    for (raw, want) in [
        ("# #foo", "foo"),
        ("#\u{3000}#\tFoo  Bar ", "foo bar"),
        ("  ## # RNA   Seq", "rna seq"),
        ("e\u{301}", "\u{e9}"),
        ("\u{130}stanbul", "i\u{307}stanbul"),
        ("c#", "c#"),
    ] {
        let once = normalize_tag(raw);
        assert_eq!(once, want, "{raw:?}");
        assert_eq!(normalize_tag(&once), once, "normalizing {raw:?} twice");
    }
    // What `check_request` keeps of `# #foo` is a tag a stored entry may hold.
    let new = NewJournalEntry {
        tags: vec!["# #foo".to_owned()],
        ..NewJournalEntry::default()
    };
    let checked = new.check_request(1_765_000_000_000).expect("valid tag");
    assert_eq!(checked.tags, ["foo"]);
    assert!(is_tags_value(&json!(checked.tags)));
}

#[test]
fn journal_title_and_recorded_at_are_bounded() {
    let long_title = NewJournalEntry {
        title: "a".repeat(JOURNAL_ENTRY_TITLE_MAX_CHARS + 1),
        ..NewJournalEntry::default()
    };
    let err = long_title
        .check_request(1_765_000_000_000)
        .expect_err("title > 300 chars refused");
    assert!(err.iter().any(|r| r.pointer == "/title"));

    let out_of_range = NewJournalEntry {
        recorded_at: Some(i64::MAX),
        ..NewJournalEntry::default()
    };
    let err = out_of_range
        .check_request(1_765_000_000_000)
        .expect_err("invalid recordedAt refused");
    assert!(err.iter().any(|r| r.pointer == "/recordedAt"));

    let defaulted = NewJournalEntry::default()
        .check_request(1_765_123_456_789)
        .expect("defaults recorded_at to now");
    assert_eq!(defaulted.recorded_at, 1_765_123_456_789);
}

#[test]
fn journal_patch_enforces_read_at_and_mutual_exclusion() {
    let body = Body::parse(json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": "hello"}]}]
    }))
    .expect("body")
    .expect("non-empty body");
    let no_read_at = JournalEntryPatch {
        body: BodyChange::Set(body.clone()),
        ..JournalEntryPatch::default()
    };
    assert!(no_read_at.check_request().is_err());

    let both = JournalEntryPatch {
        body: BodyChange::Set(body.clone()),
        append_body: Some(body.clone()),
        read_at: Some(1_000),
        ..JournalEntryPatch::default()
    };
    assert!(both.check_request().is_err());

    let append_only = JournalEntryPatch {
        append_body: Some(body),
        ..JournalEntryPatch::default()
    };
    let checked = append_only.check_request().expect("append without readAt");
    assert!(checked.has_body_write());
}

#[test]
fn raw_block_tags_field_rejects_unnormalized_or_duplicate_tags() {
    use crate::{Block, BlockType, new_id};

    let make_entry = |tags: serde_json::Value| {
        let mut block = Block {
            id: new_id(),
            container_id: new_id(),
            block_type: BlockType::JournalEntry,
            title: "Imported run".to_owned(),
            ..Block::default()
        };
        block.fields.insert(
            JOURNAL_RECORDED_AT_FIELD.to_owned(),
            json!(1_765_000_000_000_i64),
        );
        block.fields.insert(JOURNAL_TAGS_FIELD.to_owned(), tags);
        block
    };

    assert!(
        make_entry(json!(["pcr", "rna seq", "가나다"]))
            .validate()
            .is_ok()
    );
    for bad in [
        json!(["PCR"]),
        json!(["#pcr"]),
        json!([" pcr "]),
        json!(["rna   seq"]),
        json!(["e\u{0301}"]),
        json!(["pcr", "pcr"]),
    ] {
        assert!(
            make_entry(bad.clone()).validate().is_err(),
            "expected unnormalized/duplicate tags to be rejected: {bad:?}"
        );
    }
}

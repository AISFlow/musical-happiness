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

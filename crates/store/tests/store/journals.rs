//! Store integration tests for `ContainerKind::Journal`, `journal_entries`, and
//! `journal_entry_tags` under `org_wall` RLS.

use fvoci_model::journal::{
    ENTRIES_PER_JOURNAL, JOURNAL_TAGS_SUMMARY_MAX, JournalEntry, JournalEntryPatch, NewJournalEntry,
};
use fvoci_model::{Body, BodyChange, Container, ContainerKind, ContainerVisibility, new_id};
use fvoci_store::Store;
use fvoci_store::journals::JournalEntryFilter;
use serde_json::json;

use crate::common;

/// Seeds one journal and one tagged journal entry for multi-org RLS table isolation tests.
pub(crate) async fn seed_for_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    let mut journal = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        kind: ContainerKind::Journal,
        title: "tenancy journal".to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut journal, user_id)
        .await
        .expect("journal stored");
    let new = NewJournalEntry {
        title: "tenancy entry".to_owned(),
        recorded_at: Some(1_765_000_000_000),
        tags: vec!["lab".to_owned(), "protocol".to_owned()],
        body: None,
    }
    .check_request(1_765_000_000_000)
    .expect("valid journal entry");
    store
        .create_journal_entry(&journal.id, new, ENTRIES_PER_JOURNAL, user_id)
        .await
        .expect("journal entry stored");
}

async fn make_journal_with_entry(
    test: &common::TestStore,
    user_id: &str,
    journal_id: &str,
    title: &str,
    recorded_at: i64,
    tags: Vec<&str>,
    body: Option<Body>,
) -> fvoci_model::Block {
    test.create_journal_entry(
        journal_id,
        NewJournalEntry {
            title: title.to_owned(),
            recorded_at: Some(recorded_at),
            tags: tags.into_iter().map(str::to_owned).collect(),
            body,
        }
        .check_request(recorded_at)
        .expect("valid"),
        ENTRIES_PER_JOURNAL,
        user_id,
    )
    .await
    .expect("entry created")
}

async fn new_journal_container(test: &common::TestStore, user_id: &str) -> Container {
    let mut journal = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        kind: ContainerKind::Journal,
        title: "Lab Notebook".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut journal, user_id)
        .await
        .expect("journal created");
    journal
}

#[tokio::test]
async fn journal_timeline_pagination_and_tag_filters() {
    let test = common::setup().await;
    let user_id = common::user(&test, "journaler").await;
    let journal = new_journal_container(&test, &user_id).await;

    let same_ts = 1_765_100_000_000_i64;
    let earlier_ts = 1_765_090_000_000_i64;
    let body = Body::parse(json!({
        "type": "doc",
        "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "Observed baseline drift."}]},
            {"type": "taskList", "content": [
                {"type": "taskItem", "attrs": {"checked": true}, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Calibrate"}]}]},
                {"type": "taskItem", "attrs": {"checked": false}, "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Repeat"}]}]}
            ]}
        ]
    }))
    .expect("valid body");

    let e1 = make_journal_with_entry(
        &test,
        &user_id,
        &journal.id,
        "Morning run",
        earlier_ts,
        vec!["#PCR", "Run 1"],
        body,
    )
    .await;
    let e2 = make_journal_with_entry(
        &test,
        &user_id,
        &journal.id,
        "Afternoon run A",
        same_ts,
        vec!["pcr"],
        None,
    )
    .await;
    let e3 = make_journal_with_entry(
        &test,
        &user_id,
        &journal.id,
        "Afternoon run B",
        same_ts,
        vec!["review"],
        None,
    )
    .await;

    // Keyset pagination with limit = 2 returns deterministic (recorded_at DESC, id DESC).
    let page1 = test
        .list_journal_entries(
            &journal.id,
            &JournalEntryFilter {
                limit: 2,
                ..JournalEntryFilter::default()
            },
        )
        .await
        .expect("page 1");
    assert_eq!(page1.entries.len(), 2);
    assert!(page1.has_more);
    let mut tied = [e2.id.clone(), e3.id.clone()];
    tied.sort_by(|a, b| b.cmp(a));
    assert_eq!(page1.entries[0].id, tied[0]);
    assert_eq!(page1.entries[1].id, tied[1]);

    let page2 = test
        .list_journal_entries(
            &journal.id,
            &JournalEntryFilter {
                before_recorded_at: page1.next_before_recorded_at,
                before_id: page1.next_before_id.as_deref(),
                limit: 2,
                ..JournalEntryFilter::default()
            },
        )
        .await
        .expect("page 2");
    assert_eq!(page2.entries.len(), 1);
    assert!(!page2.has_more);
    assert_eq!(page2.entries[0].id, e1.id);
    assert_eq!(page2.entries[0].tasks_total, 2);
    assert_eq!(page2.entries[0].tasks_done, 1);
    assert!(page2.entries[0].has_body);

    let tags = test
        .list_journal_tags(&journal.id, JOURNAL_TAGS_SUMMARY_MAX)
        .await
        .expect("tags");
    assert_eq!(tags[0].tag, "pcr");
    assert_eq!(tags[0].count, 2);

    let filtered = test
        .list_journal_entries(
            &journal.id,
            &JournalEntryFilter {
                tag: Some("review"),
                limit: 10,
                ..JournalEntryFilter::default()
            },
        )
        .await
        .expect("filtered");
    assert_eq!(filtered.entries.len(), 1);
    assert_eq!(filtered.entries[0].id, e3.id);

    test.teardown().await;
}

#[tokio::test]
async fn journal_tag_patch_and_trash_restore_roundtrip() {
    let test = common::setup().await;
    let user_id = common::user(&test, "journaler2").await;
    let journal = new_journal_container(&test, &user_id).await;

    let ts = 1_765_100_000_000_i64;
    let e1 = make_journal_with_entry(
        &test,
        &user_id,
        &journal.id,
        "Run 1",
        ts,
        vec!["#PCR", "Run 1"],
        None,
    )
    .await;
    let e2 = make_journal_with_entry(
        &test,
        &user_id,
        &journal.id,
        "Run 2",
        ts + 1_000,
        vec!["review"],
        None,
    )
    .await;

    // Patching tags updates journal_entry_tags index.
    let patch = JournalEntryPatch {
        tags: Some(vec!["archived-tag".to_owned()]),
        body: BodyChange::Keep,
        ..JournalEntryPatch::default()
    }
    .check_request()
    .expect("valid patch");
    test.patch_journal_entry(&journal.id, &e2.id, &patch, &user_id)
        .await
        .expect("patched");
    let tags_after = test
        .list_journal_tags(&journal.id, JOURNAL_TAGS_SUMMARY_MAX)
        .await
        .expect("tags");
    assert!(tags_after.iter().any(|t| t.tag == "archived-tag"));
    assert!(!tags_after.iter().any(|t| t.tag == "review"));

    // Soft-deleting removes from live timeline & tags; restoring brings both back.
    test.delete_journal_entry(&journal.id, &e1.id, &user_id)
        .await
        .expect("deleted");
    let deleted = test
        .get_deleted_journal_entries(&journal.id, None)
        .await
        .expect("trash");
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].id, e1.id);

    let restored = JournalEntry::from(
        test.undelete_journal_entry(&journal.id, &e1.id, ENTRIES_PER_JOURNAL, &user_id)
            .await
            .expect("restored"),
    );
    assert_eq!(restored.id, e1.id);
    assert_eq!(restored.tags, vec!["pcr", "run 1"]);

    test.teardown().await;
}

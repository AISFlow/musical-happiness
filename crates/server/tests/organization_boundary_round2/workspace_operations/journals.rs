//! Positive parity for every journal operation: CRUD, timeline pagination, tags,
//! body versions, diff, immutable SHA-256 ELN revision seals, counter-sign, receipt,
//! trash/restore, and read-only shared public links.

use fvoci_store::Tenant;
use serde_json::json;

use super::super::common::TestServer;
use super::Case;

pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let journal = create_journal(case).await;
    let entry = create_and_edit_entry(case, &journal).await;
    exercise_versions_and_seals(case, server, &journal, &entry).await;
    exercise_shared_link(case, &journal, &entry).await;
    exercise_trash_and_restore(case, &journal, &entry).await;
}

async fn create_journal(case: &mut Case) -> String {
    let made = case
        .run(
            "createJournal",
            &[],
            json!({
                "title": format!("secret {} journal", case.label),
                "visibility": "private"
            }),
        )
        .await
        .value();
    let journal = case.remember(&made, "id");
    case.present("getJournals", &[], &journal).await;
    journal
}

async fn create_and_edit_entry(case: &mut Case, journal: &str) -> String {
    let made = case
        .run(
            "createJournalEntry",
            &[("journalId", journal)],
            json!({
                "title": format!("secret {} run log", case.label),
                "tags": ["lab", "wet-bench"],
                "body": {
                    "type": "doc",
                    "content": [{"type": "paragraph", "content": [
                        {"type": "text", "text": format!("secret {} initial", case.label)}
                    ]}]
                }
            }),
        )
        .await
        .value();
    let entry = case.remember(&made, "id");
    case.present("listJournalEntries", &[("journalId", journal)], &entry)
        .await;
    case.present("listJournalTags", &[("journalId", journal)], "lab")
        .await;

    let of_entry = &[("journalId", journal), ("entryId", entry.as_str())];
    for said in ["first", "second"] {
        let read = case
            .present("getJournalEntry", of_entry, &entry)
            .await
            .value();
        let body = json!({
            "type": "doc",
            "content": [{"type": "paragraph", "content": [
                {"type": "text", "text": format!("secret {} {said} revision", case.label)}
            ]}]
        });
        case.run(
            "patchJournalEntry",
            of_entry,
            json!({"readAt": read["updatedAt"], "body": body}),
        )
        .await;
    }
    entry
}

async fn exercise_versions_and_seals(
    case: &mut Case,
    server: &TestServer,
    journal: &str,
    entry: &str,
) {
    let of_entry = &[("journalId", journal), ("entryId", entry)];
    case.run("keepJournalEntryBodyVersion", of_entry, json!({}))
        .await;
    let listed = case
        .run("getJournalEntryBodyVersions", of_entry, json!({}))
        .await
        .value();
    let version_of = |at: usize| {
        listed[at]["version"]
            .as_i64()
            .expect("a version")
            .to_string()
    };
    let (newer, older) = (version_of(0), version_of(1));
    let of_older = &[
        ("journalId", journal),
        ("entryId", entry),
        ("version", older.as_str()),
    ];
    case.run("getJournalEntryBodyVersion", of_older, json!({}))
        .await;
    case.run(
        "getJournalEntryBodyVersionDiff",
        &[
            ("journalId", journal),
            ("entryId", entry),
            ("fromVersion", older.as_str()),
            ("toVersion", newer.as_str()),
        ],
        json!({}),
    )
    .await;
    let sealed = case
        .run(
            "sealJournalEntryBodyVersion",
            of_older,
            json!({"note": format!("secret {} journal seal", case.label)}),
        )
        .await
        .value();
    case.remember(&sealed, "id");
    let verified = case
        .run("verifyJournalEntryRevisionSeal", of_older, json!({}))
        .await
        .value();
    assert_eq!(verified["verified"], true, "{verified}");
    let receipt = case
        .run(
            "downloadJournalEntryRevisionSealReceipt",
            of_older,
            json!({}),
        )
        .await;
    assert!(receipt.text().contains(&case.org), "receipt names org");

    let peer_seal = server
        .app
        .scoped(Tenant::org(&case.org).expect("an organization"))
        .seal_page_body_version(
            journal,
            entry,
            newer.parse().expect("version"),
            &case.peer,
            "",
        )
        .await
        .expect("peer seals newer revision");
    case.identifiers.push(peer_seal.id);
    case.run(
        "counterSignJournalEntryRevisionSeal",
        &[
            ("journalId", journal),
            ("entryId", entry),
            ("version", newer.as_str()),
        ],
        json!({"note": "reviewed"}),
    )
    .await;
    let seals = case
        .run("listJournalEntryRevisionSeals", of_entry, json!({}))
        .await
        .value();
    assert_eq!(seals.as_array().map(Vec::len), Some(2), "{seals}");

    case.run("restoreJournalEntryBodyVersion", of_older, json!({}))
        .await;
}

async fn exercise_shared_link(case: &mut Case, journal: &str, entry: &str) {
    let at = &[("containerId", journal)];
    let sharing = case
        .run("setPublicLink", at, json!({"enabled": true}))
        .await
        .value();
    let token = sharing["token"].as_str().expect("journal read token");
    let of_entry = &[("containerId", journal), ("entryId", entry)];
    for (operation, params, expected) in [
        ("getSharedJournalEntries", &at[..], entry),
        ("getSharedJournalEntry", &of_entry[..], entry),
        ("getSharedJournalTags", &at[..], "lab"),
    ] {
        let request = super::with_query(case.request(operation, params), "readToken", token);
        let response = case.send(operation, request).await;
        assert!(
            response.text().contains(expected),
            "{operation} returns its own content"
        );
        assert!(
            !response.text().contains(&case.user),
            "{operation} hides user IDs"
        );
        assert!(
            !response.text().contains(&case.workspace),
            "{operation} hides workspace ID"
        );
    }
}

async fn exercise_trash_and_restore(case: &mut Case, journal: &str, entry: &str) {
    let of_entry = &[("journalId", journal), ("entryId", entry)];
    case.run("deleteJournalEntry", of_entry, json!({})).await;
    case.present("getDeletedJournalEntries", &[("journalId", journal)], entry)
        .await;
    case.run("restoreJournalEntry", of_entry, json!({})).await;
}

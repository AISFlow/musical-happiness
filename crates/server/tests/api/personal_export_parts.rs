//! The member's own data download in parts (`GET /users/me/personal-data/export?
//! workspaceId=…`), for an archive too large to write whole within its time: a part
//! holds one workspace's containers with the profile and the study data of its
//! organization, the parts hold together what the whole archive holds, a guest takes
//! the part of what it wrote, a workspace the session does not let in is none, and
//! the parts have an hourly allowance of their own.

use std::collections::{BTreeMap, BTreeSet};

use fvoci_model::{ContainerMember, ContainerRole, UserWorkspace, new_id};
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS};
use crate::guests::guest_of_the_workspace;
use crate::own_space::own_workspace;
use crate::personal_export_kinds::{
    EXPORT, archive, archive_at, doc, held_in, journal_with, json_entry, made,
};
use crate::trash_valve_feedback::confirm_password;

/// The download of the part of the workspace `workspace_id`.
fn part_of(workspace_id: &str) -> String {
    format!("{EXPORT}?workspaceId={workspace_id}")
}

/// The paths of the entries of an archive but its manifest, which each part has of its
/// own.
fn paths(entries: &BTreeMap<String, String>) -> BTreeSet<String> {
    entries
        .keys()
        .filter(|path| *path != "manifest.json")
        .cloned()
        .collect()
}

/// Each part holds its workspace's containers alone, says which workspace it is of, and
/// the parts, one a workspace the member is let into, hold together every entry the
/// whole archive holds.
#[tokio::test]
async fn the_parts_hold_together_what_the_whole_archive_holds() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = &confirm_password(&ts, &ts.client).await;
    journal_with(client, TEST_WS, "Shared Log", &["Shared words"]).await;
    let own = format!("/w/{}", own_workspace(client).await.id);
    journal_with(client, &own, "Own Log", &["Own words"]).await;
    let workspaces: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();

    let whole = archive(client).await;
    let mut together = BTreeSet::new();
    for workspace in &workspaces {
        let part = archive_at(client, &part_of(&workspace.id)).await;
        let manifest = json_entry(&part, "manifest.json");
        assert_eq!(manifest["workspaceId"], workspace.id.as_str(), "{manifest}");
        if workspace.id == TEST_WORKSPACE_ID {
            assert!(
                !held_in(&part, "journals", "Shared Log").is_empty(),
                "the workspace's journal: {:?}",
                part.keys()
            );
            assert!(
                held_in(&part, "journals", "Own Log").is_empty(),
                "none of another workspace's: {:?}",
                part.keys()
            );
        }
        together.extend(paths(&part));
    }
    assert_eq!(together, paths(&whole), "the parts hold the whole archive");
    assert!(
        json_entry(&whole, "manifest.json")
            .get("workspaceId")
            .is_none(),
        "the whole archive is of no one workspace"
    );
    ts.teardown().await;
}

/// A guest takes the part of the workspace it is a guest of: what it wrote in what it
/// was let into, and nothing a member wrote there nor anything of its other workspaces.
#[tokio::test]
async fn a_guest_takes_the_part_of_what_it_wrote() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = &confirm_password(&ts, &ts.client).await;
    let guest = guest_of_the_workspace(&ts).await;
    let invited = journal_with(first, TEST_WS, "Invited Journal", &["For the guest"]).await;
    journal_with(first, TEST_WS, "Uninvited Journal", &["Not for the guest"]).await;
    first
        .add_member(&ContainerMember::new(
            &invited,
            &guest,
            ContainerRole::Editor,
        ))
        .await
        .check_ok();
    let second = &confirm_password(&ts, &ts.client2).await;
    let words = json!({"title": "Guest words", "body": doc("Guest words")});
    made(
        second,
        &format!("{TEST_WS}/journals/{invited}/entries"),
        &words,
    )
    .await;
    let theirs = format!("/w/{}", own_workspace(second).await.id);
    journal_with(second, &theirs, "Their Own Log", &["Their own words"]).await;

    let part = archive_at(second, &part_of(TEST_WORKSPACE_ID)).await;
    let paths: Vec<&String> = part.keys().collect();
    assert_eq!(
        held_in(&part, "journals", "Invited Journal").len(),
        1,
        "the guest's entry in the journal it was let into: {paths:?}"
    );
    assert!(
        !part
            .values()
            .any(|text| text.contains("For the guest") || text.contains("Not for the guest")),
        "nothing a member wrote: {paths:?}"
    );
    assert!(
        held_in(&part, "journals", "Their Own Log").is_empty(),
        "nothing of the guest's other workspaces: {paths:?}"
    );
    ts.teardown().await;
}

/// The part of a workspace the session does not let the member in is not found, as a
/// workspace that is not there: another member's own space, and no workspace at all.
#[tokio::test]
async fn a_part_of_a_workspace_the_member_is_not_let_into_is_not_found() {
    let ts = Setup::native().start().await.init_basic().await;
    let first = &confirm_password(&ts, &ts.client).await;
    let theirs = own_workspace(&ts.client2).await.id;
    for workspace_id in [theirs, new_id()] {
        first.get(&part_of(&workspace_id)).await.check_not_found();
    }
    ts.teardown().await;
}

/// The parts of the archive are counted apart from the whole archive, 30 an hour: after
/// the five whole archives an hour a part is still let in, and the 31st part within the
/// hour is refused as too many, with the reason the whole archive's limit has
/// (`personal_export_rate_limited`), which the web tells in the same plain line.
#[tokio::test]
async fn the_parts_have_an_hourly_allowance_of_their_own() {
    let ts = Setup::native().start().await.init_basic().await;
    let client = &confirm_password(&ts, &ts.client).await;
    let own = own_workspace(client).await.id;
    for _ in 0..5 {
        archive(client).await;
    }
    let refused = client.get(EXPORT).await;
    assert_eq!(
        refused.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        refused.text()
    );
    for part in 1..=30 {
        let let_in = client.get(&part_of(&own)).await;
        assert_eq!(
            (part, let_in.status),
            (part, StatusCode::OK),
            "{}",
            let_in.text()
        );
    }
    let refused = client.get(&part_of(&own)).await;
    assert_eq!(
        refused.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        refused.text()
    );
    assert_eq!(
        refused.error_reason(),
        "personal_export_rate_limited",
        "{}",
        refused.text()
    );
    ts.teardown().await;
}

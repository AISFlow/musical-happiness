//! The wall for a guest and for time entries: a guest signs in through the provider as
//! a guest, and a password session starts, logs and sees no time in an organization
//! that takes no password.

use serde_json::{Value, json};

use super::{Scene, boards, check_sso_required, id_of, made, through_provider, tie, walled};
use crate::common::{PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS};
use crate::fake_oidc::CLIENT_ID;
use crate::own_space::workspaces_and_own;

/// A guest of a board of an organization that takes no password gets in through its
/// provider as the guest they are, whether the organization lets newcomers in through
/// it or not: their board opens, and they join nothing else.
#[tokio::test]
async fn a_guest_signs_in_through_the_provider_as_a_guest() {
    for auto_join in [false, true] {
        let scene = Scene::start().await;
        let (ts, org_id) = (&scene.ts, &scene.org_id);
        let board = json!({"visibility": "private", "title": "For a guest"});
        let board = id_of(&made(&ts.client, &boards(), &board).await);
        let guests = format!("{ROOT_WS}/guest-invitations");
        let guests = ts.client.put(&guests, &json!({"enabled": true})).await;
        guests.check_ok();
        let link = json!({"role": "guest", "containerId": board});
        let link = made(&ts.client, &format!("{ROOT_WS}/invitations"), &link).await;
        let accept = json!({"token": link["token"], "account": {
            "username": "guest", "email": "guest@example.com", "password": PASSWORD,
        }});
        let accepted = ts.anonymous().post("/invitations/accept", &accept).await;
        accepted.check_ok();
        let guest = ts.login("guest", PASSWORD).await;
        let guest_id = guest.me().await.id;
        tie(ts, &guest, &scene.fake, "guest").await;
        let settings = json!({
            "issuer": scene.fake.issuer, "clientId": CLIENT_ID,
            "autoJoin": auto_join, "ssoRequired": true,
        });
        let admin = scene.admin().await;
        admin.put(&scene.provider(), &settings).await.check_ok();
        let on_the_board = format!("{ROOT_WS}/containers/{board}");
        scene.check_closed(&guest, &on_the_board).await;

        let through = through_provider(ts, &scene.fake, org_id, "guest").await;
        assert_eq!(through.me().await.id, guest_id, "autoJoin {auto_join}");
        through.get(&on_the_board).await.check_ok();
        let (workspaces, _own) = workspaces_and_own(&through).await;
        let workspaces = workspaces.iter().map(|one| (one.id.as_str(), one.role));
        // A guest still, of that workspace alone, and no member of the organization.
        let expected = [(ROOT_WORKSPACE_ID, fvoci_model::WorkspaceRole::Guest)];
        let workspaces: Vec<_> = workspaces.collect();
        assert_eq!(workspaces, expected, "autoJoin {auto_join}");
        let member = ts.app.store().is_organization_member(&guest_id).await;
        assert!(!member.expect("the membership"), "autoJoin {auto_join}");
        scene.end().await;
    }
}

/// Time entries obey the SSO wall: a password session is refused with 401 `sso_required`
/// when starting or logging time on a card or course unit of an SSO-required organization
/// (whether `workspaceId` is sent or omitted), and sees nothing of entries recorded there
/// across `active`, `entries`, `stop`, `patch`, and `delete`.
#[tokio::test]
async fn time_entries_obey_the_sso_wall() {
    const START: &str = "/users/me/time/start";
    const ENTRIES: &str = "/users/me/time/entries";
    let (scene, named, admin) = walled().await;
    let (client, here) = (&scene.ts.client, ROOT_WORKSPACE_ID);
    let (card, unit) = (&named.card_id, &named.unit_id);

    // Password session cannot start or log time on either a card or a unit behind the wall,
    // whether workspaceId is supplied or resolved from blockId.
    for (path, body) in [
        (
            START,
            json!({"workspaceId": here, "blockId": card, "kind": "work"}),
        ),
        (START, json!({"blockId": card, "kind": "work"})),
        (
            START,
            json!({"workspaceId": here, "blockId": unit, "kind": "study"}),
        ),
        (START, json!({"blockId": unit, "kind": "study"})),
        (
            ENTRIES,
            json!({"workspaceId": here, "blockId": card, "kind": "work",
                "startedAt": 1_000, "endedAt": 2_000}),
        ),
        (
            ENTRIES,
            json!({"blockId": unit, "kind": "lecture", "startedAt": 3_000, "endedAt": 4_000}),
        ),
    ] {
        check_sso_required(&client.post(path, &body).await, &named.org_id);
    }

    // Provider session succeeds for both manual log and active timer.
    let manual = json!({"blockId": unit, "kind": "lecture",
        "startedAt": 1_000, "endedAt": 6_000, "note": "sso unit"});
    let manual = id_of(&made(&admin, ENTRIES, &manual).await);
    let active = json!({"blockId": card, "kind": "work", "note": "sso active"});
    let active = id_of(&made(&admin, START, &active).await["entry"]);

    // Password session sees nothing of the walled organization's entries and cannot
    // stop, edit, or delete them.
    let shown: Value = client.get("/users/me/time/active").await.ok_json();
    assert_eq!(shown["entry"], Value::Null, "hidden active timer");
    let shown: Value = client.get(ENTRIES).await.ok_json();
    assert_eq!(shown["entries"], json!([]), "hidden list");
    assert_eq!(shown["summary"]["totalMs"], 0, "hidden from the summary");
    assert_eq!(shown["summary"]["count"], 0, "hidden from the summary");
    let (manual_at, active_at) = (format!("{ENTRIES}/{manual}"), format!("{ENTRIES}/{active}"));
    let tampered = json!({"note": "tampered"});
    for refused in [
        client.post_empty("/users/me/time/stop").await,
        client.patch(&manual_at, &tampered).await,
        client.delete(&manual_at).await,
        client.delete(&active_at).await,
    ] {
        refused.check_not_found();
    }
    // Starting a personal timer stops the walled active timer without leaking it in `stopped`.
    let own = made(client, START, &json!({"kind": "study"})).await;
    assert!(
        own.get("stopped").is_none(),
        "leaks the closed timer: {own}"
    );

    // Provider session sees both its entries intact (active one now stopped) and none of
    // the password-protected personal space entry.
    let shown: Value = admin.get(ENTRIES).await.ok_json();
    assert_eq!(shown["summary"]["count"], 2, "both of the organization's");
    let entries = shown["entries"].as_array().expect("entries").iter();
    let intact = entries.filter(|one| one["id"] == *manual && one["note"] == "sso unit");
    assert_eq!(intact.count(), 1, "the manual entry is intact");
    scene.end().await;
}

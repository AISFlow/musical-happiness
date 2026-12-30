//! What kind a container is: a body makes a board and no other kind, the audit names a
//! wiki as it names a board, and no patch changes the kind of either.

use serde_json::{Value, json};

use super::{
    Done as _, World, ids, made, made_id, private, refuse_a_board_of_kinds, refuse_to_subscribe,
};
use crate::common::ROOT_WS;

/// What makes a board by a body makes no wiki or course, and nothing else is made or
/// changed by the refusal. The board a guest is invited to may be a wiki. A course unit
/// accepts subscriptions; a chapter does not.
#[tokio::test]
async fn a_board_is_made_no_other_kind_and_a_guest_is_invited_to_every_kind() {
    let world = World::start().await;
    let client = &world.ts.client;
    let [board, wiki, course] = world.three().await;
    refuse_a_board_of_kinds(client, ROOT_WS, &["wiki", "course", "trip"]).await;
    for (list, seeded) in [("wikis", &wiki), ("courses", &course)] {
        let listed = client.get(&format!("{ROOT_WS}/{list}")).await;
        assert_eq!(ids(&listed), [seeded.container.as_str()], "only the seeded");
    }

    let guests = format!("{ROOT_WS}/guest-invitations");
    client
        .put(&guests, &json!({"enabled": true}))
        .await
        .check_done();
    for target in [&wiki.container, &course.container] {
        let guest = json!({"role": "guest", "containerId": target});
        made(client, &format!("{ROOT_WS}/invitations"), &guest).await;
    }

    let subscribed = json!({"blockId": course.block, "blockType": "unit", "userId": world.me});
    made(client, &format!("{ROOT_WS}/subscriptions"), &subscribed).await;
    let units = format!("{ROOT_WS}/courses/{}/units", course.container);
    let chapter = json!({"kind": "chapter", "title": "a chapter"});
    let chapter = made_id(client, &units, &chapter).await;
    refuse_to_subscribe(&world, ROOT_WS, &chapter, "unit").await;

    // The wiki is as it was, and so is the board's card.
    let wiki = format!("{ROOT_WS}/containers/{}", wiki.container);
    let read: Value = client.get(&wiki).await.ok_json();
    assert_ne!(read["title"], "changed");
    let card = format!("{ROOT_WS}/cards/{}", board.block);
    let card: Value = client.get(&card).await.ok_json();
    assert_eq!(card["title"], "a card");
    world.ts.teardown().await;
}

/// The audit of the workspace names the wiki an administrator of the workspace put
/// themselves on, as it names a board, to who sees it.
#[tokio::test]
async fn the_audit_names_a_wiki_as_it_names_a_board() {
    let world = World::start().await;
    let (administrator, maker) = (&world.ts.client, &world.ts.client2);
    let named = [
        ("boards", "Roadmap"),
        ("wikis", "Plans"),
        ("courses", "Curriculum"),
    ];
    let mut containers = Vec::new();
    for (path, title) in named {
        let new = json!({"visibility": "private", "title": title});
        let id = made_id(maker, &format!("{ROOT_WS}/{path}"), &new).await;
        let member = json!({"containerId": id, "userId": world.me, "role": "admin"});
        let members = format!("{ROOT_WS}/containers/{id}/members");
        made(administrator, &members, &member).await;
        containers.push((id, title));
    }
    let audit = administrator.get(&format!("{ROOT_WS}/audit")).await;
    audit.check_done();
    let audit = audit.value();
    let records = audit.as_array().expect("a list");
    for (id, title) in containers {
        let named: Vec<&Value> = records
            .iter()
            .filter(|record| record["targetId"] == json!(id))
            .map(|record| &record["targetName"])
            .collect();
        assert_eq!(named, [&json!(title)], "the records about {title}");
    }
    world.ts.teardown().await;
}

/// Nothing changes the kind of a board or a wiki: a patch that names a kind, its own
/// too, is refused at `/kind` and changes nothing; a member a patch does not know is
/// left out, as it was.
#[tokio::test]
async fn a_patch_that_names_a_kind_is_refused() {
    let world = World::start().await;
    let client = &world.ts.client;
    let [board, wiki, course] = world.three().await;
    for (things, own) in [(&board, "board"), (&wiki, "wiki"), (&course, "course")] {
        let at = format!("{ROOT_WS}/containers/{}", things.container);
        for kind in ["board", "wiki", "course", "page", ""] {
            let patch = json!({"kind": kind, "title": "changed"});
            let refused = client.patch(&at, &patch).await;
            refused.check_bad_request();
            assert_eq!(refused.refused_at(), "/kind", "{own} as {kind:?}");
        }
        let read = client.get(&at).await.value();
        assert_eq!((&read["kind"], &read["title"]), (&json!(own), &json!("")));
        let patch = json!({"unknown": true, "title": "changed"});
        client.patch(&at, &patch).await.check_done();
    }
    // Who does not see the board is told it is not there, whatever the patch names.
    let unseen = made_id(client, &format!("{ROOT_WS}/boards"), &private()).await;
    let unseen = format!("{ROOT_WS}/containers/{unseen}");
    let other = &world.ts.client2;
    let with_kind = other.patch(&unseen, &json!({"kind": "wiki"})).await;
    let without = other.patch(&unseen, &json!({"title": "x"})).await;
    with_kind.check_not_found();
    assert_eq!(with_kind.problem(), without.problem());
    world.ts.teardown().await;
}

//! The passages marked in the reader, each changed by its author alone, the FSRS card a
//! passage makes for its author once and leads back to, and who has no reader at all:
//! a guest, and the owner of a personal space, whose things are never sent out.

use fvoci_model::WorkspaceRole;
use fvoci_model::fsrs::{FsrsCardKind, FsrsCardList, FsrsSourceJump, FsrsSourceKind};
use fvoci_model::reader::{ReaderHighlight, ReaderHighlightCard, ReaderItemDetail};
use reqwest::StatusCode;
use serde_json::json;

use super::{clip, with_a_site};
use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID};
use crate::fake_web::FakeWeb;
use crate::own_space::own_workspace;
use crate::plans::{check_plan_limit, on as entitlements_on};

#[tokio::test]
async fn a_highlight_is_its_authors_and_makes_them_one_card() {
    let (ts, site) = with_a_site().await;
    let kept: ReaderItemDetail = clip(&ts.client, &site.at("/article/marked"))
        .await
        .created_json();
    let item = format!("{TEST_WS}/reader/items/{}", kept.item.id);
    let made = ts
        .client2
        .post(
            &format!("{item}/highlights"),
            &json!({"quoteText": "A calm {{c2::paragraph}}", "note": "", "startOffset": 0, "endOffset": 16}),
        )
        .await;
    made.check_created();
    let highlight: ReaderHighlight = made.created_json();
    assert!(highlight.mine);
    let at = format!("{item}/highlights/{}", highlight.id);
    ts.client
        .patch(&at, &json!({"note": "mine now"}))
        .await
        .check_forbidden();
    ts.client.delete(&at).await.check_forbidden();
    ts.client
        .post(&format!("{at}/fsrs-card"), &json!({"cardKind": "qa"}))
        .await
        .check_forbidden();
    let patched: ReaderHighlight = ts
        .client2
        .patch(&at, &json!({"color": "pink"}))
        .await
        .ok_json();
    assert_eq!(patched.color.as_str(), "pink");

    let card = format!("{at}/fsrs-card");
    let unknown_deck = json!({"cardKind": "qa", "deckContainerId": UNKNOWN_ID});
    ts.client2
        .post(&card, &unknown_deck)
        .await
        .check_not_found();
    let first = ts.client2.post(&card, &json!({"cardKind": "cloze"})).await;
    first.check_created();
    let first: ReaderHighlightCard = first.created_json();
    assert_eq!(first.card.card.card_kind, FsrsCardKind::Cloze);
    assert_eq!(
        first.card.card.front,
        "{{c1::A calm { {c2: :paragraph} } }}"
    );
    assert_eq!(first.card.card.back, "marked");
    let source = first.card.card.source.clone().expect("a source");
    assert_eq!(
        (source.kind, source.target_id.as_str()),
        (FsrsSourceKind::Reader, kept.item.id.as_str())
    );
    assert_eq!(source.section_anchor, format!("hl-{}", highlight.id));
    let again = ts.client2.post(&card, &json!({"cardKind": "qa"})).await;
    again.check_ok();
    let again: ReaderHighlightCard = again.ok_json();
    assert_eq!(
        again.card.card.id, first.card.card.id,
        "one card a highlight"
    );

    let jump: FsrsSourceJump = ts
        .client2
        .get(&format!(
            "{TEST_WS}/learning/fsrs/cards/{}/source",
            first.card.card.id
        ))
        .await
        .ok_json();
    assert!(jump.available, "{jump:?}");
    assert_eq!(jump.source_kind, Some(FsrsSourceKind::Reader));
    assert_eq!(jump.target_title.as_deref(), Some("marked"));
    assert_eq!(jump.section_anchor, Some(format!("hl-{}", highlight.id)));

    let seen_by_author: ReaderItemDetail = ts.client2.get(&item).await.ok_json();
    assert_eq!(
        seen_by_author.highlights[0].fsrs_card_id.as_deref(),
        Some(first.card.card.id.as_str())
    );
    let seen_by_another: ReaderItemDetail = ts.client.get(&item).await.ok_json();
    assert_eq!(
        seen_by_another.highlights[0].fsrs_card_id, None,
        "a card is its owner's"
    );
    assert!(!seen_by_another.highlights[0].mine);

    ts.client2.delete(&at).await.check_no_content();
    let cards: FsrsCardList = ts
        .client2
        .get(&format!("{TEST_WS}/learning/fsrs/cards"))
        .await
        .ok_json();
    assert_eq!(cards.cards.len(), 1, "the card stays");
    ts.teardown().await;
}

#[tokio::test]
async fn an_item_is_deleted_by_whom_saved_it_or_an_administrator() {
    let (ts, site) = with_a_site().await;
    // The first user administers the workspace (an organization's founder works in it
    // as what the workspace makes them); the second works in it.
    set_role(&ts, &ts.client.me().await.id, WorkspaceRole::Admin).await;
    let of_admin: ReaderItemDetail = clip(&ts.client, &site.at("/article/admins"))
        .await
        .created_json();
    let of_member: ReaderItemDetail = clip(&ts.client2, &site.at("/article/members"))
        .await
        .created_json();
    let item = |id: &str| format!("{TEST_WS}/reader/items/{id}");
    ts.client2
        .delete(&item(&of_admin.item.id))
        .await
        .check_forbidden();
    ts.client
        .delete(&item(&of_member.item.id))
        .await
        .check_no_content();
    ts.client
        .delete(&item(&of_admin.item.id))
        .await
        .check_no_content();
    ts.client
        .get(&item(&of_admin.item.id))
        .await
        .check_not_found();
    let bad = ts
        .client
        .post(
            &format!("{}/highlights", item(UNKNOWN_ID)),
            &json!({"quoteText": "x", "startOffset": 0, "endOffset": 1}),
        )
        .await;
    bad.check_not_found();
    ts.teardown().await;
}

#[tokio::test]
async fn a_card_of_a_highlight_takes_fsrs_in_the_plan() {
    let site = FakeWeb::start().await;
    let ts = Setup::native()
        .configure(entitlements_on)
        .configure(|config| config.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;
    let kept: ReaderItemDetail = clip(&ts.client, &site.at("/article/planned"))
        .await
        .created_json();
    let item = format!("{TEST_WS}/reader/items/{}", kept.item.id);
    let highlight: ReaderHighlight = ts
        .client
        .post(
            &format!("{item}/highlights"),
            &json!({"quoteText": "A calm", "startOffset": 0, "endOffset": 6}),
        )
        .await
        .created_json();
    let refused = ts
        .client
        .post(
            &format!("{item}/highlights/{}/fsrs-card", highlight.id),
            &json!({"cardKind": "qa"}),
        )
        .await;
    check_plan_limit(&refused, "can_use_fsrs");
    ts.teardown().await;
}

#[tokio::test]
async fn a_guest_and_a_personal_space_have_no_reader() {
    let site = FakeWeb::start().await;
    let ts = Setup::native()
        .configure(|config| config.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;
    let guest = ts.add_user("reader-guest").await;
    set_role(&ts, &guest.me().await.id, WorkspaceRole::Guest).await;
    let own = own_workspace(&ts.client).await;
    for (client, workspace) in [(&guest, TEST_WORKSPACE_ID), (&ts.client, own.id.as_str())] {
        let at = format!("/w/{workspace}/reader");
        client.get(&format!("{at}/feeds")).await.check_not_found();
        client.get(&format!("{at}/items")).await.check_not_found();
        let clipped = client
            .post(
                &format!("{at}/clips"),
                &json!({"url": site.at("/article/private")}),
            )
            .await;
        clipped.check_status(StatusCode::NOT_FOUND);
        let feed = client
            .post(
                &format!("{at}/feeds"),
                &json!({"url": site.at("/feed.xml")}),
            )
            .await;
        feed.check_not_found();
    }
    assert!(
        site.asked().is_empty(),
        "nothing of a personal space is fetched: {:?}",
        site.asked()
    );
    ts.teardown().await;
}

/// Gives `user_id` `role` in the test workspace, which every user of a test is let into.
async fn set_role(ts: &TestServer, user_id: &str, role: WorkspaceRole) {
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = '{}' WHERE user_id = '{user_id}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'",
            role.as_str()
        ))
        .await
        .expect("the role is set");
}

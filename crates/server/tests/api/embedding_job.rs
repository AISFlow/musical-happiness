//! The embedding job (`search::tend_embeddings`) against a fake of the platform's service
//! (`fake_embedder`): an organization is resolved once and its text queued, embedded
//! and written; nothing of a space of a person or of its diary reaches the service; a
//! failing service leaves the organization alone and gives its sources back uncounted;
//! and a source whose vector has no direction is recorded and fails no other of its
//! batch.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use fvoci_server::search::{EmbedRun, tend_embeddings};
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::new_card;
use crate::diaries::{a_diary, text_of, write_body, written};
use crate::fake_embedder::{FakeEmbedder, NO_DIRECTION, REFUSED_TEXT};

/// A server whose platform's embedding service is `fake`, with its two users, and a
/// clock the test moves.
async fn started(fake: &FakeEmbedder) -> (TestServer, Arc<AtomicI64>) {
    let th = Setup::local_mode()
        .search(fake.settings())
        .start()
        .await
        .init_basic()
        .await;
    let now = Arc::new(AtomicI64::new(th.app.store().now_millis()));
    let read = Arc::clone(&now);
    th.app
        .store()
        .clock()
        .set_source(move || read.load(Ordering::SeqCst));
    (th, now)
}

/// A board of `workspace` (`/w/<id>`).
async fn a_board(client: &Client, workspace: &str, workspace_id: &str) -> String {
    let board: Value = client
        .post(
            &format!("{workspace}/boards"),
            &json!({"workspaceId": workspace_id, "title": "papers", "visibility": "private"}),
        )
        .await
        .created_json();
    text_of(&board, "id")
}

/// A card of `board` in `workspace` (`/w/<id>`), with a body of one paragraph.
async fn a_card_in(client: &Client, workspace: &str, board: &str, title: &str, text: &str) {
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]});
    let _: Value = client
        .post(
            &format!("{workspace}/boards/{board}/cards"),
            &json!({"title": title, "body": body}),
        )
        .await
        .created_json();
}

/// Runs the job until a run does nothing, at most 12 times, and adds up what it did.
async fn until_quiet(th: &TestServer) -> EmbedRun {
    let mut all = EmbedRun::default();
    for _ in 0..12 {
        let run = tend_embeddings(&th.app).await;
        if run == EmbedRun::default() {
            return all;
        }
        all.orgs += run.orgs;
        all.written += run.written;
        all.failed += run.failed;
        all.released += run.released;
    }
    panic!("the job never went quiet: {all:?}");
}

#[tokio::test]
async fn a_shared_organizations_text_is_embedded_and_nothing_of_a_space_or_its_diary_is_sent() {
    let fake = FakeEmbedder::start().await;
    let (th, _) = started(&fake).await;
    let client = &th.client;
    let shared = a_board(client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(client, &shared, "환불 규정", "shared-refund 결제 후 7일").await;
    let own = crate::own_space::own_workspace(client).await.id;
    let space = format!("/w/{own}");
    let private = a_board(client, &space, &own).await;
    a_card_in(
        client,
        &space,
        &private,
        "private-card",
        "private-card-body 기후",
    )
    .await;
    let diary = a_diary(client, &space).await;
    let made = written(client, &diary, &json!({"date": "2024-02-29"})).await;
    let entry = format!("{diary}/entries/{}", text_of(&made, "id"));
    let kept = write_body(client, &entry, &made, "private-diary-entry 계약").await;

    let done = until_quiet(&th).await;
    assert!(
        done.written >= 1 && done.failed == 0 && done.released == 0,
        "{done:?}"
    );
    let heard = fake.heard();
    assert!(
        heard.iter().any(|text| text.contains("shared-refund")),
        "{heard:?}"
    );
    for private in ["private-card", "private-diary-entry"] {
        assert!(
            !heard.iter().any(|text| text.contains(private)),
            "{private} was sent: {heard:?}"
        );
    }
    assert_eq!(
        until_quiet(&th).await,
        EmbedRun::default(),
        "and nothing is owed again"
    );
    let sent = heard.len();
    a_card_in(
        client,
        &space,
        &private,
        "another private card",
        "private-card-later",
    )
    .await;
    write_body(client, &entry, &kept, "private-diary-entry again").await;
    until_quiet(&th).await;
    assert_eq!(
        fake.heard().len(),
        sent,
        "a later write of the space is owed nothing either"
    );
}

#[tokio::test]
async fn a_failing_service_leaves_the_organization_alone_and_gives_its_sources_back_uncounted() {
    let fake = FakeEmbedder::start().await;
    let (th, now) = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "neural network", "graph learning").await;
    fake.fail_with(Some(503));
    let failing = until_quiet(&th).await;
    assert!(
        failing.released >= 1 && failing.written == 0 && failing.failed == 0,
        "{failing:?}"
    );
    let asked = fake.heard().len();
    assert_eq!(until_quiet(&th).await, EmbedRun::default(), "left alone");
    assert_eq!(fake.heard().len(), asked, "and not asked meanwhile");

    fake.fail_with(None);
    now.fetch_add(31_000, Ordering::SeqCst);
    let back = until_quiet(&th).await;
    assert!(
        back.written >= 1 && back.failed == 0,
        "once its time is up: {back:?}"
    );
}

#[tokio::test]
async fn a_source_whose_vector_has_no_direction_is_recorded_and_fails_no_other_of_its_batch() {
    let fake = FakeEmbedder::start().await;
    let (th, now) = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "quantum error", "correction").await;
    new_card(&th.client, &board, "broken", NO_DIRECTION).await;
    new_card(&th.client, &board, "protein folding", "language model").await;
    let first = until_quiet(&th).await;
    assert_eq!((first.failed, first.released), (1, 0), "{first:?}");
    assert!(first.written >= 2, "the others of its batch: {first:?}");
    let alone = fake
        .heard()
        .iter()
        .filter(|text| text.contains(NO_DIRECTION))
        .count();
    assert_eq!(alone, 2, "sent in its batch, then alone");

    let mut failures = 1;
    for _ in 0..12 {
        now.fetch_add(3_600_000, Ordering::SeqCst);
        let again = until_quiet(&th).await;
        assert_eq!(again.written, 0, "{again:?}");
        failures += again.failed;
    }
    assert_eq!(failures, 8, "taken eight times, then given up");
}

#[tokio::test]
async fn a_text_the_provider_refuses_is_counted_beside_others_answered_and_alone_moves_on() {
    let fake = FakeEmbedder::start().await;
    let (th, now) = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "quantum error", "correction").await;
    new_card(&th.client, &board, "too long", REFUSED_TEXT).await;
    new_card(&th.client, &board, "protein folding", "language model").await;
    let first = until_quiet(&th).await;
    assert_eq!((first.failed, first.released), (1, 0), "{first:?}");
    assert!(first.written >= 2, "the others of its batch: {first:?}");

    // Alone, none of its turn answered: the provider's, but counted all the same.
    let mut failures = 1;
    for _ in 0..12 {
        now.fetch_add(3_600_000, Ordering::SeqCst);
        let again = until_quiet(&th).await;
        assert_eq!(again.written, 0, "{again:?}");
        failures += again.failed;
    }
    assert_eq!(failures, 8, "taken eight times, then given up");
}

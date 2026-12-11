//! The embedding job (`search::tend_embeddings`) against a fake of the platform's service
//! (`fake_embedder`): an organization is resolved once and its text queued, embedded
//! and written; nothing of a space of a person or of its diary reaches the service; a
//! failing service leaves the organization alone and gives its sources back uncounted;
//! and a source whose vector has no direction is recorded and fails no other of its
//! batch. An organization left lexical by its plan comes to a model once the plan lets
//! it; a turn stops sending once the plan takes the capability away under it; and a
//! model taken away goes with every vector before one is active again.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use fvoci_server::search::{EmbedRun, tend_embeddings};
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::new_card;
use crate::diaries::{a_diary, text_of, write_body, written};
use crate::fake_embedder::{FakeEmbedder, NO_DIRECTION, REFUSED_TEXT};

/// A server whose platform's embedding service is `fake`, with its two users, and a
/// clock the test moves.
async fn started(fake: &FakeEmbedder) -> (TestServer, Arc<AtomicI64>) {
    started_with(fake, |_| {}).await
}

/// [`started`], its configuration changed by `change`.
async fn started_with(
    fake: &FakeEmbedder,
    change: impl FnOnce(&mut fvoci_server::config::Configuration) + 'static,
) -> (TestServer, Arc<AtomicI64>) {
    let th = Setup::local_mode()
        .configure(change)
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
pub(crate) async fn a_board(client: &Client, workspace: &str, workspace_id: &str) -> String {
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
pub(crate) async fn a_card_in(
    client: &Client,
    workspace: &str,
    board: &str,
    title: &str,
    text: &str,
) {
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
pub(crate) async fn until_quiet(th: &TestServer) -> EmbedRun {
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

/// How many rows `table` holds, of every organization.
async fn rows(th: &TestServer, table: &str) -> usize {
    th.app
        .store()
        .system()
        .texts_unchecked(&format!("SELECT 1::text FROM {table}"))
        .await
        .expect("counted")
        .len()
}

/// Whether the plan lets the organization use the platform's hosted embeddings.
#[derive(Debug, Clone, Copy)]
enum Hosted {
    Allowed,
    Refused,
}

/// The organization of the test and the client of its operator
/// ([`crate::plans::operator`]): the session `th.client` had is gone.
async fn operator(th: &TestServer) -> (String, Client) {
    let org_id = crate::oidc::org_of(th).await;
    (org_id, crate::plans::operator(th, &th.client).await)
}

/// Sets the hosted embeddings of the plan of the organization `org_id`, as `operator`.
async fn hosted((org_id, operator): &(String, Client), hosted: Hosted) {
    let allowed = matches!(hosted, Hosted::Allowed);
    let body = json!({"overrides": {"canUseHostedEmbeddings": allowed}, "reason": "embeddings"});
    let _: Value = crate::plans::grant(operator, org_id, &body).await.ok_json();
}

#[tokio::test]
async fn an_organization_left_lexical_by_its_plan_comes_to_a_model_once_the_plan_lets_it() {
    let fake = FakeEmbedder::start().await;
    let (th, _) = started_with(&fake, crate::plans::on).await;
    let operator = operator(&th).await;
    hosted(&operator, Hosted::Refused).await;
    let board = a_board(&operator.1, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&operator.1, &board, "환불 규정", "upgraded-refund").await;
    until_quiet(&th).await;
    assert!(fake.heard().is_empty(), "nothing sent without the plan");
    assert_eq!(until_quiet(&th).await, EmbedRun::default(), "and idle");

    hosted(&operator, Hosted::Allowed).await;
    let done = until_quiet(&th).await;
    assert!(done.written >= 1, "{done:?}");
    assert!(
        fake.heard()
            .iter()
            .any(|text| text.contains("upgraded-refund")),
        "embedded once the plan lets it"
    );
}

#[tokio::test]
async fn a_turn_sends_nothing_more_once_the_plan_takes_the_capability_away_under_it() {
    let fake = FakeEmbedder::start().await;
    let (th, _) = started_with(&fake, crate::plans::on).await;
    let operator = operator(&th).await;
    hosted(&operator, Hosted::Allowed).await;
    let board = a_board(&operator.1, TEST_WS, TEST_WORKSPACE_ID).await;
    // About twenty chunks of 512 characters: three calls at least.
    new_card(&operator.1, &board, "long", &"refund ".repeat(1_500)).await;
    let held = fake.hold_next();
    let app = th.app.clone();
    let runs = tokio::spawn(async move {
        let mut written = 0;
        for _ in 0..12 {
            let run = tend_embeddings(&app).await;
            if run == EmbedRun::default() {
                break;
            }
            written += run.written + run.failed;
        }
        written
    });
    tokio::time::timeout(Duration::from_secs(30), held.came())
        .await
        .expect("the first call comes");
    let first = fake.heard().len();
    hosted(&operator, Hosted::Refused).await;
    held.let_go();
    let written = runs.await.expect("the runs");
    assert_eq!(written, 0, "nothing of the turn kept, nor failed");
    assert_eq!(
        fake.heard().len(),
        first,
        "nothing sent past the call under way"
    );
    assert_eq!(rows(&th, "block_vectors").await, 0);
}

#[tokio::test]
async fn a_model_taken_away_goes_with_every_vector_before_one_is_active_again() {
    let fake = FakeEmbedder::start().await;
    let (th, _) = started(&fake).await;
    let board = a_board(&th.client, TEST_WS, TEST_WORKSPACE_ID).await;
    new_card(&th.client, &board, "neural network", "graph learning").await;
    until_quiet(&th).await;
    let before = rows(&th, "block_vectors").await;
    assert!(before >= 1, "embedded");
    // As a change of the endpoint leaves the settings (the store's put).
    th.app
        .store()
        .system()
        .execute_unchecked(
            "UPDATE org_embeddings SET active_provider = NULL, active_model = NULL, \
             active_dimensions = NULL, purge_pending = true, backfill_stage = NULL \
             WHERE active_model IS NOT NULL",
        )
        .await
        .expect("taken away");
    tend_embeddings(&th.app).await;
    assert_eq!(
        rows(&th, "block_vectors").await,
        0,
        "every vector of before goes first"
    );
    until_quiet(&th).await;
    assert_eq!(rows(&th, "block_vectors").await, before, "then all again");
}

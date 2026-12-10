//! The turns of the embedding job's organizations and the change of a model: the
//! organization served the longest ago comes first, however many sources another owes,
//! and one whose provider refused waits out its pause; a change of model deletes the
//! former vectors a batch at a time and owes everything again, and no model owes
//! nothing. A retry that is due is taken beside fresh work however much of it there is;
//! and a vector written while its source is being removed waits for nothing and is not
//! written. An organization is resolved again after the job's period or once its plan is
//! written; and a change of endpoint takes the active model away and purges all, a
//! change of anything else not.

use std::time::Duration;

use fvoci_model::search::embedding::{ModelId, Provider};
use fvoci_store::ApiKeyChange;
use fvoci_store::embeddings::{OrgEmbeddingsChange, Written};

use crate::attachment_search::insert_card_with_files;
use crate::common;

use super::{NOW, a_card, activate, embed, model, rows, take_all};

/// The lease the tests take jobs under.
const LEASE: i64 = 60_000;

#[tokio::test]
async fn the_organization_served_the_longest_ago_comes_first_whatever_another_owes() {
    let test = common::setup().await;
    let user_id = common::user(&test, "batcher").await;
    common::works_in(&test, &test.workspace_id, &user_id).await;
    let board = common::create_test_boards(&test, &test.workspace_id, &user_id, 1)
        .await
        .remove(0);
    // A batch of one organization (a Zotero import) beside another's single page.
    for at in 0..20 {
        insert_card_with_files(
            &test,
            &board.id,
            &user_id,
            &format!("논문 {at}"),
            "초록",
            &[],
        )
        .await;
    }
    let (other_org, other_workspace) = common::organization(&test, "other").await;
    let other = test.for_org(&other_org).expect("an identifier");
    let other_user = common::user(&other, "single").await;
    common::works_in(&other, &other_workspace, &other_user).await;
    let other_board = common::create_test_boards(&other, &other_workspace, &other_user, 1)
        .await
        .remove(0);
    insert_card_with_files(&other, &other_board.id, &other_user, "한 쪽", "본문", &[]).await;

    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    activate(&other, &other_org, &active).await;
    let system = test.system();
    let first = system
        .embedding_orgs_due(NOW, 1)
        .await
        .expect("due")
        .remove(0)
        .org_id;
    system
        .serve_embedding_org(&first, NOW)
        .await
        .expect("served");
    let second = system
        .embedding_orgs_due(NOW, 1)
        .await
        .expect("due")
        .remove(0)
        .org_id;
    assert_ne!(
        first, second,
        "the other comes next, however many the first owes"
    );
    system
        .serve_embedding_org(&second, NOW + 1)
        .await
        .expect("served");
    let third = system
        .embedding_orgs_due(NOW, 1)
        .await
        .expect("due")
        .remove(0)
        .org_id;
    assert_eq!(third, first, "and then the first again");

    // A provider that refused leaves its organization alone until the pause ends.
    system
        .pause_embedding_org(&first, NOW + 5_000, "provider_refused")
        .await
        .expect("paused");
    let due: Vec<_> = system
        .embedding_orgs_due(NOW, 10)
        .await
        .expect("due")
        .into_iter()
        .map(|org| org.org_id)
        .collect();
    assert_eq!(due, std::slice::from_ref(&second));
    assert_eq!(
        system
            .embedding_orgs_due(NOW + 5_000, 10)
            .await
            .expect("due")
            .len(),
        2
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_change_of_model_deletes_the_former_vectors_a_batch_at_a_time_and_owes_all_again() {
    let test = common::setup().await;
    let (user_id, board_id, _) = a_card(&test, "하나", "본문").await;
    insert_card_with_files(&test, &board_id, &user_id, "둘", "본문", &[]).await;
    let former = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &former).await;
    for job in take_all(&test, &test.org_id).await {
        embed(&test, &test.org_id, &job, &former, &[1, 2, 3]).await;
    }
    assert_eq!(rows(&test, "block_vectors").await, 6);

    let next = model("text-embedding-3-large");
    assert!(
        test.activate_embeddings(Some(&next))
            .await
            .expect("changed")
    );
    assert!(
        !test
            .activate_embeddings(Some(&next))
            .await
            .expect("the same"),
        "no change"
    );
    let system = test.system();
    assert_eq!(
        system
            .purge_embeddings(&test.org_id, Some(&next), 4)
            .await
            .expect("a batch"),
        4
    );
    assert_eq!(
        system
            .purge_embeddings(&test.org_id, Some(&next), 4)
            .await
            .expect("a batch"),
        2
    );
    assert_eq!(
        system
            .purge_embeddings(&test.org_id, Some(&next), 4)
            .await
            .expect("the end"),
        0
    );
    assert!(
        !test.org_embeddings().await.expect("read").purge_pending,
        "the purge is over"
    );
    while system
        .backfill_embeddings(&test.org_id, 1)
        .await
        .expect("a batch")
        .is_some()
    {}
    assert_eq!(
        take_all(&test, &test.org_id).await.len(),
        2,
        "both owed again"
    );

    assert!(test.activate_embeddings(None).await.expect("off"));
    while system
        .purge_embeddings(&test.org_id, None, 100)
        .await
        .expect("a batch")
        > 0
    {}
    assert_eq!(
        rows(&test, "embedding_jobs").await,
        0,
        "nothing owed with no model"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_retry_that_is_due_is_taken_whatever_fresh_work_is_owed_beside_it() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    common::works_in(&test, &test.workspace_id, &user_id).await;
    let board = common::create_test_boards(&test, &test.workspace_id, &user_id, 1)
        .await
        .remove(0);
    for at in 0..12 {
        let title = format!("카드 {at}");
        insert_card_with_files(&test, &board.id, &user_id, &title, "본문", &[]).await;
    }
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    let system = test.system();
    let failed = system
        .take_embedding_jobs(&test.org_id, NOW, NOW + LEASE, 1)
        .await
        .expect("taken")
        .remove(0);
    system
        .fail_embedding_job(
            &test.org_id,
            &failed,
            "provider_unavailable",
            Some(NOW + 30_000),
            NOW,
        )
        .await
        .expect("recorded");
    // Eleven fresh sources are owed beside it, more than a turn takes.
    let later = system
        .take_embedding_jobs(&test.org_id, NOW + 30_000, NOW + 30_000 + LEASE, 8)
        .await
        .expect("taken");
    assert_eq!(later.len(), 8);
    assert!(
        later.iter().any(|job| job.source == failed.source),
        "the retry due is among them"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_vector_written_while_its_source_is_removed_waits_for_nothing_and_is_not_written() {
    let test = common::setup().await;
    let (_, _, card) = a_card(&test, "지워질 카드", "본문").await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let job = take_all(&test, &test.org_id).await.remove(0);
    let mut remover = common::connect_past_the_store(&test.database_connection()).await;
    // The removal holds the source's row, as its DELETE does before it reaches the queue.
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SELECT 1 FROM search_blocks WHERE block_id = '{}' FOR UPDATE",
        card.id
    )))
    .execute(&mut remover)
    .await
    .expect("held");
    let written = tokio::time::timeout(
        Duration::from_secs(5),
        embed(&test, &test.org_id, &job, &active, &[3]),
    )
    .await;
    assert_eq!(
        written.expect("the write waits for no removal"),
        Written::Stale
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "DELETE FROM search_blocks WHERE block_id = '{}'; COMMIT",
        card.id
    )))
    .execute(&mut remover)
    .await
    .expect("the removal goes on and takes the queue's row");
    assert_eq!(rows(&test, "embedding_jobs").await, 0);
    assert_eq!(rows(&test, "block_vectors").await, 0);
    test.teardown().await;
}

#[tokio::test]
async fn an_organization_is_resolved_again_past_its_time_or_once_its_plan_is_written() {
    let test = common::setup().await;
    let system = test.system();
    let (other_org, _) = common::organization(&test, "other").await;
    let to_resolve = async |stale_before: i64| {
        system
            .embedding_orgs_to_resolve(stale_before, 10)
            .await
            .expect("read")
    };
    let both = to_resolve(NOW).await;
    assert!(
        both.contains(&test.org_id) && both.contains(&other_org),
        "never resolved: {both:?}"
    );
    activate(&test, &test.org_id, &model("BAAI/bge-m3")).await;
    test.note_embeddings_resolved(NOW).await.expect("noted");
    assert_eq!(
        to_resolve(NOW).await,
        std::slice::from_ref(&other_org),
        "the one never resolved, not the one resolved at the time"
    );
    assert_eq!(
        to_resolve(NOW + 1).await[0],
        other_org,
        "never resolved first"
    );
    assert!(
        to_resolve(NOW + 1).await.contains(&test.org_id),
        "past its time"
    );

    system
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET tier = tier WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("the plan is written");
    assert!(
        to_resolve(NOW).await.contains(&test.org_id),
        "a plan written forgets when it was resolved"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_change_of_endpoint_takes_the_model_away_and_purges_all_a_change_of_else_not() {
    let test = common::setup().await;
    let admin = common::user(&test, "admin").await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = 'admin' WHERE user_id = '{admin}'"
    ))
    .await
    .expect("an administrator");
    let at = |endpoint: &str, private_only: bool| OrgEmbeddingsChange {
        provider: Provider::Custom,
        model: Some("default".parse().expect("a model")),
        endpoint: Some(endpoint.to_owned()),
        api_key: ApiKeyChange::Keep,
        private_only,
    };
    let put = async |change: OrgEmbeddingsChange| {
        test.put_org_embeddings(&change, &admin)
            .await
            .expect("changed")
    };
    put(at("https://embed-a.example.org/v1/embeddings", false)).await;
    let custom = ModelId {
        provider: Provider::Custom,
        model: "default".parse().expect("a model"),
    };
    let (_, _, _) = a_card(&test, "카드", "본문").await;
    activate(&test, &test.org_id, &custom).await;
    let job = take_all(&test, &test.org_id).await.remove(0);
    assert_eq!(
        embed(&test, &test.org_id, &job, &custom, &[4]).await,
        Written::Written
    );

    let kept = put(at("https://embed-a.example.org/v1/embeddings", true)).await;
    assert_eq!(
        kept.active.as_ref(),
        Some(&custom),
        "another setting keeps it"
    );
    let moved = put(at("https://embed-b.example.org/v1/embeddings", true)).await;
    assert_eq!(moved.active, None, "another endpoint takes it away");
    assert!(moved.purge_pending, "and everything of it is to go");
    while test
        .system()
        .purge_embeddings(&test.org_id, None, 100)
        .await
        .expect("a batch of the purge")
        > 0
    {}
    assert_eq!(
        rows(&test, "block_vectors").await,
        0,
        "the vectors of the model of the same name over the endpoint before"
    );
    test.teardown().await;
}

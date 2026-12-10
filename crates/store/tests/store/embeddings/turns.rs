//! The turns of the embedding job's organizations and the change of a model: the
//! organization served the longest ago comes first, however many sources another owes,
//! and one whose provider refused waits out its pause; a change of model deletes the
//! former vectors a batch at a time and owes everything again, and no model owes
//! nothing.

use crate::attachment_search::insert_card_with_files;
use crate::common;

use super::{NOW, a_card, activate, embed, model, rows, take_all};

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

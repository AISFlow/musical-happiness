//! The embeddings of an organization's text in the store: nothing is owed before a model
//! is active, and then every block, file and page of the library is, once; an edit takes
//! the vectors in its own transaction and owes the source again, so that what was read
//! before it is never written over it; a space of a person and its diary are owed
//! nothing, read for nothing and sent nowhere; a failure is owed later and given up past
//! the most, and given another go by a change of the settings; the organization served the longest ago comes first, however many sources
//! another owes; a change of model deletes the former vectors a batch at a time and owes
//! everything again; and a card in the trash takes its vectors, and is owed again once
//! back. The searches by vectors are [`nearest`]'s.

mod nearest;
mod turns;

use fvoci_model::search::embedding::{DIMENSIONS, Embedding, ModelId, Provider};
use fvoci_model::{Block, BlockPatch};
use fvoci_store::embeddings::{EmbeddingSource, OrgEmbeddingsChange, TakenJob, Written};
use fvoci_store::{ApiKeyChange, Store};

use crate::attachment_search::{insert_card_with_files, save_doc_file};
use crate::common::{self, TestStore};

/// The lease the tests take jobs under, and when: far from the store's clock.
pub(crate) const NOW: i64 = 1_000;
const LEASE: i64 = NOW + 60_000;

/// The model of the tests' vectors.
pub(crate) fn model(name: &str) -> ModelId {
    ModelId {
        provider: Provider::Hosted,
        model: name.parse().expect("a model's name"),
    }
}

/// A vector of its own for each `seed`, and the same for the same seed.
pub(crate) fn vector(seed: u64) -> Embedding {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let components: Vec<f32> = (0..DIMENSIONS)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            f32::from(u16::try_from(state % 2001).expect("small")) / 1000.0 - 1.0
        })
        .collect();
    Embedding::parse(&components).expect("a vector")
}

/// How many rows `table` has, in every organization.
pub(crate) async fn rows(store: &Store, table: &str) -> usize {
    store
        .system()
        .texts_unchecked(&format!("SELECT 1::text FROM {table}"))
        .await
        .expect("the rows are counted")
        .len()
}

/// Every job the organization owes now, taken with its text.
pub(crate) async fn take_all(store: &Store, org_id: &str) -> Vec<TakenJob> {
    store
        .system()
        .take_embedding_jobs(org_id, NOW, LEASE, 64)
        .await
        .expect("the jobs are taken")
}

/// Makes `model` the organization's, and does what the job then does: deletes what is
/// not of it, and queues all the organization's text.
pub(crate) async fn activate(store: &Store, org_id: &str, active: &ModelId) {
    let rev = store.org_embeddings().await.expect("read").revision;
    store
        .activate_embeddings(Some(active), rev)
        .await
        .expect("the model is active");
    let system = store.system();
    while system
        .purge_embeddings(org_id, Some(active), rev, 100)
        .await
        .expect("a batch of the purge")
        > 0
    {}
    while system
        .backfill_embeddings(org_id, 2)
        .await
        .expect("a batch of the backfill")
        .is_some()
    {}
}

/// Writes a vector of `seed` for each of `job`'s chunks (`chunks` of them).
pub(crate) async fn embed(
    store: &Store,
    org_id: &str,
    job: &TakenJob,
    active: &ModelId,
    seeds: &[u64],
) -> Written {
    let rev = store.org_embeddings().await.expect("read").revision;
    let vectors: Vec<Embedding> = seeds.iter().copied().map(vector).collect();
    store
        .system()
        .write_embeddings(org_id, job, active, rev, &vectors)
        .await
        .expect("the vectors are written")
}

/// The embeddings of `store`'s organization in every table of theirs, for
/// `tenancy_tables`: its model active, the vectors of a block, a file and a page of the
/// library, and the rest of its text still owed.
pub(crate) async fn seed_for_tenancy(store: &Store) {
    let org_id = store.tenant().org_id().expect("an organization");
    let active = model("tenancy");
    activate(store, &org_id, &active).await;
    let mut embedded = Vec::new();
    for job in take_all(store, &org_id).await {
        let kind = std::mem::discriminant(&job.source);
        if !embedded.contains(&kind) {
            let written = embed(store, &org_id, &job, &active, &[1]).await;
            assert_eq!(written, Written::Written, "{:?}", job.source);
            embedded.push(kind);
        }
    }
    assert_eq!(
        embedded.len(),
        3,
        "a block, a file and a page of the library"
    );
}

/// A board of the test's organization, a writer of it, and a card on it.
pub(crate) async fn a_card(test: &TestStore, title: &str, body: &str) -> (String, String, Block) {
    let user_id = common::user(test, "writer").await;
    common::works_in(test, &test.workspace_id, &user_id).await;
    let board = common::create_test_boards(test, &test.workspace_id, &user_id, 1)
        .await
        .remove(0);
    let card = insert_card_with_files(test, &board.id, &user_id, title, body, &[]).await;
    (user_id, board.id, card)
}

#[tokio::test]
async fn nothing_is_owed_before_a_model_is_active_and_then_each_source_once() {
    let test = common::setup().await;
    let (_, board_id, card) = a_card(&test, "환불 규정", "결제 후 7일").await;
    save_doc_file(
        &test,
        &test.org_id,
        &board_id,
        "s.pdf",
        "계약서.pdf",
        "pdf",
        "특약 조항",
    )
    .await;
    assert_eq!(
        rows(&test, "embedding_jobs").await,
        0,
        "no model, nothing owed"
    );

    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let due = test
        .system()
        .embedding_orgs_due(NOW, 10)
        .await
        .expect("due");
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].settings.active.as_ref(), Some(&active));
    let mut taken = take_all(&test, &test.org_id).await;
    taken.sort_by(|a, b| a.source.cmp(&b.source));
    let texts: Vec<_> = taken
        .iter()
        .map(|job| (&job.source, job.text.as_str()))
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert_eq!(
        texts[0],
        (
            &EmbeddingSource::Block(card.id.clone()),
            "환불 규정\n결제 후 7일"
        )
    );
    assert!(texts[1].1.starts_with("계약서.pdf\n특약 조항"), "{texts:?}");
    assert!(
        take_all(&test, &test.org_id).await.is_empty(),
        "a job taken is held until its lease ends"
    );

    for job in &taken {
        assert_eq!(
            embed(&test, &test.org_id, job, &active, &[1, 2]).await,
            Written::Written
        );
    }
    assert_eq!(
        rows(&test, "embedding_jobs").await,
        0,
        "nothing is owed any more"
    );
    assert_eq!(
        rows(&test, "block_vectors").await + rows(&test, "file_vectors").await,
        4
    );
    let progress = test
        .embedding_progress(Some(&active))
        .await
        .expect("progress");
    assert_eq!(
        (
            progress.embedded_chunks,
            progress.owed,
            progress.backfilling
        ),
        (4, 0, false)
    );
    test.teardown().await;
}

#[tokio::test]
async fn an_edit_takes_the_vectors_in_its_transaction_and_a_vector_read_before_it_is_never_written()
{
    let test = common::setup().await;
    let (user_id, _, card) = a_card(&test, "초안", "본문").await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let first = take_all(&test, &test.org_id).await.remove(0);
    assert_eq!(
        embed(&test, &test.org_id, &first, &active, &[7]).await,
        Written::Written
    );
    assert_eq!(rows(&test, "block_vectors").await, 1);
    let edit = async |title: &str| {
        let patch = BlockPatch {
            title: Some(title.to_owned()),
            ..BlockPatch::default()
        };
        test.patch_block(&card.id, &patch, &user_id)
            .await
            .expect("edited");
    };

    edit("고친 제목").await;
    assert_eq!(
        rows(&test, "block_vectors").await,
        0,
        "the edit took the vectors"
    );
    let read = take_all(&test, &test.org_id).await.remove(0);
    assert_eq!(read.text, "고친 제목\n본문");

    // Edited again after it was read, before its vectors are written.
    edit("다시 고친 제목").await;
    assert_eq!(
        embed(&test, &test.org_id, &read, &active, &[8]).await,
        Written::Stale
    );
    assert_eq!(
        rows(&test, "block_vectors").await,
        0,
        "nothing of the text before"
    );
    let again = take_all(&test, &test.org_id).await.remove(0);
    assert_eq!(again.text, "다시 고친 제목\n본문");
    assert!(
        again.generation > read.generation,
        "owed by the second edit"
    );
    // Asked while its job is still owed: the model alone refuses the write, and the job
    // is kept for the organization's own.
    let other = model("other-model");
    assert_eq!(
        embed(&test, &test.org_id, &again, &other, &[9]).await,
        Written::Stale,
        "of a model no more the organization's, nothing is written"
    );
    assert_eq!(rows(&test, "block_vectors").await, 0);
    assert_eq!(
        embed(&test, &test.org_id, &again, &active, &[9]).await,
        Written::Written,
        "the job refused for its model is still owed"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_space_of_a_person_and_its_diary_are_owed_nothing_and_never_read() {
    let test = common::setup().await;
    let user_id = common::user(&test, "diarist").await;
    let (own, workspace_id) = common::in_own_space(&test, &user_id).await;
    let own_org = own.tenant().org_id().expect("a space");
    let diary = own
        .create_diary(
            crate::diaries::new_diary(&workspace_id),
            &user_id,
            fvoci_model::DiaryMaking::Another,
        )
        .await
        .expect("a diary");
    let diary_id = diary.diary.id;
    let entry = crate::diaries::written(&own, &diary_id, "2026-12-01", &user_id).await;
    let board = common::create_test_boards(&own, &workspace_id, &user_id, 1)
        .await
        .remove(0);
    let card = insert_card_with_files(&own, &board.id, &user_id, "개인 메모", "비밀", &[]).await;

    // Even with a model active, as no server lets a space of a person have.
    activate(&own, &own_org, &model("BAAI/bge-m3")).await;
    assert_eq!(
        rows(&test, "embedding_jobs").await,
        0,
        "no trigger, no backfill queued it"
    );

    // A row put in the queue past the store is read for nothing, and goes.
    for id in [&entry.id, &card.id] {
        common::execute_raw(
            &test.administrator_database_connection(),
            &format!("INSERT INTO embedding_jobs (org_id, block_id) VALUES ('{own_org}', '{id}')"),
        )
        .await;
    }
    assert_eq!(rows(&test, "embedding_jobs").await, 2);
    assert!(
        take_all(&test, &own_org).await.is_empty(),
        "no text of it is read"
    );
    assert_eq!(rows(&test, "embedding_jobs").await, 0, "and the rows went");
    test.teardown().await;
}

#[tokio::test]
async fn a_failure_is_owed_later_and_given_up_past_the_most() {
    let test = common::setup().await;
    a_card(&test, "제목", "본문").await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let job = take_all(&test, &test.org_id).await.remove(0);
    assert_eq!(job.attempts, 1);
    let system = test.system();
    system
        .fail_embedding_job(
            &test.org_id,
            &job,
            "provider_unavailable",
            Some(NOW + 30_000),
            NOW,
        )
        .await
        .expect("recorded");
    assert!(
        system
            .embedding_orgs_due(NOW, 10)
            .await
            .expect("due")
            .is_empty(),
        "owed later"
    );
    let later = system
        .take_embedding_jobs(&test.org_id, NOW + 30_000, NOW + 90_000, 8)
        .await
        .expect("taken");
    assert_eq!(later.len(), 1);
    assert_eq!(later[0].attempts, 2, "counted again");

    system
        .fail_embedding_job(&test.org_id, &later[0], "vector_not_finite", None, NOW)
        .await
        .expect("given up");
    let progress = test
        .embedding_progress(Some(&active))
        .await
        .expect("progress");
    assert_eq!((progress.owed, progress.failed), (0, 1));
    let dead = test
        .texts_unchecked("SELECT failure FROM embedding_jobs WHERE dead_at IS NOT NULL")
        .await
        .expect("read");
    assert_eq!(dead, ["vector_not_finite"]);
    assert!(
        system
            .take_embedding_jobs(&test.org_id, NOW + 86_400_000, NOW + 86_460_000, 8)
            .await
            .expect("taken")
            .is_empty(),
        "a dead letter is never taken"
    );

    let admin = common::user(&test, "admin").await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = 'admin' WHERE user_id = '{admin}'"
    ))
    .await
    .expect("an administrator");
    let change = OrgEmbeddingsChange {
        provider: Provider::Hosted,
        model: None,
        endpoint: None,
        api_key: ApiKeyChange::Keep,
        private_only: true,
    };
    test.put_org_embeddings(&change, &admin)
        .await
        .expect("changed");
    let progress = test
        .embedding_progress(Some(&active))
        .await
        .expect("progress");
    assert_eq!(
        (progress.owed, progress.failed),
        (1, 0),
        "a change of the settings gives it another go"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_card_in_the_trash_takes_its_vectors_and_is_owed_again_once_back() {
    let test = common::setup().await;
    let (user_id, _, card) = a_card(&test, "휴지통", "본문").await;
    let active = model("BAAI/bge-m3");
    activate(&test, &test.org_id, &active).await;
    let job = take_all(&test, &test.org_id).await.remove(0);
    embed(&test, &test.org_id, &job, &active, &[5]).await;
    assert_eq!(rows(&test, "block_vectors").await, 1);

    test.delete_block(&card.id, &user_id)
        .await
        .expect("trashed");
    assert_eq!(
        rows(&test, "block_vectors").await,
        0,
        "the trash took its vectors"
    );
    assert_eq!(
        rows(&test, "embedding_jobs").await,
        0,
        "and it is owed nothing"
    );
    test.undelete_block(&card.id, &user_id)
        .await
        .expect("restored");
    let again = take_all(&test, &test.org_id).await;
    assert_eq!(again.len(), 1, "owed again once back");
    assert_eq!(again[0].source, EmbeddingSource::Block(card.id.clone()));
    test.teardown().await;
}

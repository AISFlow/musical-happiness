//! Regression tests for embedding pipeline re-queueing on restore/cancel (Item 4)
//! and claim-time `source_text` exclusions (Item 5).

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, TripSectionKind, new_id,
    note_field_map,
};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::embeddings::{EmbeddingSource, Written};
use fvoci_store::paper::prepare_pages_for_storage;
use fvoci_store::testing::time_sql;
use fvoci_store::{OrgDeletionAsked, WorkspaceTrashing};

use super::{BoardFlavor, T0, seed_board_with_doc};
use crate::attachment_search::plain_body;
use crate::common::{self, TestStore};
use crate::embeddings::{
    activate as activate_emb, embed as embed_job, model as emb_model, take_all,
};
use crate::paper_rag::upload_dav_file;
use crate::webhooks::admin;

async fn job_count(test: &TestStore, org_id: &str) -> i64 {
    test.system()
        .texts_unchecked(&format!(
            "SELECT count(*)::text FROM embedding_jobs WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("count embedding_jobs")[0]
        .parse()
        .expect("integer count")
}

async fn upload_indexed_pdf(
    test: &TestStore,
    parent_id: &str,
    name: &str,
    actor: &str,
    seed: u8,
    page_text: &str,
) -> String {
    let node = upload_dav_file(test, parent_id, name, actor, seed).await;
    let pages = prepare_pages_for_storage(&[(1, page_text.to_owned())]);
    assert!(
        test.replace_library_pages(&node.id, &node.etag, &pages)
            .await
            .expect("replace library pages"),
        "replace_library_pages must succeed for {name}"
    );
    node.id
}

/// Item 4 (a, b): Restoring a trashed workspace re-enqueues eligible blocks, files, and
/// workspace DAV library pages (while keeping templates excluded) both after a model
/// switch/activation and after a worker claimed and dropped pending jobs while trashed.
#[tokio::test]
async fn restore_workspace_requeues_eligible_embeddings() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_ws_restore").await;

    // (a) Trash workspace W -> activate model -> restore W -> take_all includes W's sources.
    let ws_a = common::workspace_of(&test, &[&alice]).await;
    let (card_a, file_a) =
        seed_board_with_doc(&test, &ws_a, &alice, BoardFlavor::Live, "wsa").await;
    let (tpl_a, _) = seed_board_with_doc(&test, &ws_a, &alice, BoardFlavor::Template, "tpla").await;
    let root_a = test
        .ensure_workspace_root(&ws_a, &alice)
        .await
        .expect("ws_a dav root");
    let pdf_a = upload_indexed_pdf(&test, &root_a.id, "wsa.pdf", &alice, 31, "wsa page").await;

    assert_eq!(
        test.trash_workspace(&ws_a, &alice)
            .await
            .expect("trash ws_a"),
        WorkspaceTrashing::Done
    );
    activate_emb(&test, &test.org_id, &emb_model("restore-v1")).await;
    let while_trashed: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(!while_trashed.contains(&EmbeddingSource::Block(card_a.clone())));
    assert!(!while_trashed.contains(&EmbeddingSource::File(file_a.clone())));
    assert!(!while_trashed.contains(&EmbeddingSource::Page {
        dav_node_id: pdf_a.clone(),
        page_number: 1,
    }));

    test.restore_workspace(&ws_a, &alice)
        .await
        .expect("restore ws_a");
    let after_a: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(
        after_a.contains(&EmbeddingSource::Block(card_a)),
        "{after_a:?}"
    );
    assert!(
        after_a.contains(&EmbeddingSource::File(file_a)),
        "{after_a:?}"
    );
    assert!(
        after_a.contains(&EmbeddingSource::Page {
            dav_node_id: pdf_a,
            page_number: 1,
        }),
        "{after_a:?}"
    );
    assert!(
        !after_a.contains(&EmbeddingSource::Block(tpl_a)),
        "templates must stay excluded after workspace restore"
    );

    // (b) Model already active -> create in W2 -> trash W2 -> worker drops pending jobs ->
    // restore W2 without editing -> take_all includes W2's card & file.
    let ws_b = common::workspace_of(&test, &[&alice]).await;
    let (card_b, file_b) =
        seed_board_with_doc(&test, &ws_b, &alice, BoardFlavor::Live, "wsb").await;
    assert_eq!(
        test.trash_workspace(&ws_b, &alice)
            .await
            .expect("trash ws_b"),
        WorkspaceTrashing::Done
    );
    let dropped = take_all(&test, &test.org_id).await;
    assert!(dropped.is_empty(), "trashed workspace jobs must be dropped");
    let b_left = test
        .system()
        .texts_unchecked(&format!(
            "SELECT count(*)::text FROM embedding_jobs \
             WHERE block_id = '{card_b}' OR file_id = '{file_b}'"
        ))
        .await
        .expect("count b jobs");
    assert_eq!(b_left, ["0"], "worker must drop trashed workspace jobs");

    test.restore_workspace(&ws_b, &alice)
        .await
        .expect("restore ws_b");
    let after_b: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(
        after_b.contains(&EmbeddingSource::Block(card_b)),
        "{after_b:?}"
    );
    assert!(
        after_b.contains(&EmbeddingSource::File(file_b)),
        "{after_b:?}"
    );
    test.teardown().await;
}

/// Item 4 (c): Restoring a trashed DAV file re-enqueues its library pages in the same tx.
#[tokio::test]
async fn dav_restore_requeues_embeddings() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_dav_restore").await;
    activate_emb(&test, &test.org_id, &emb_model("dav-v1")).await;
    let _ = take_all(&test, &test.org_id).await;

    let ws = common::workspace_of(&test, &[&alice]).await;
    let root = test
        .ensure_workspace_root(&ws, &alice)
        .await
        .expect("dav root");
    let pdf_id = upload_indexed_pdf(&test, &root.id, "paper.pdf", &alice, 41, "dav text").await;
    test.delete_dav_node(&pdf_id, &alice, &DavWriteGuard::default())
        .await
        .expect("trash dav pdf");
    assert!(
        take_all(&test, &test.org_id).await.is_empty(),
        "trashed DAV node job must be dropped"
    );
    assert_eq!(job_count(&test, &test.org_id).await, 0);

    let restored = test
        .restore_deleted_dav_node(
            DavTrashTarget::Workspace {
                workspace_id: &ws,
                also_personal_of: None,
            },
            &pdf_id,
        )
        .await
        .expect("restore dav pdf");
    assert!(matches!(restored, DavRestoreOutcome::Restored(_)));
    let taken_dav: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert_eq!(
        taken_dav,
        vec![EmbeddingSource::Page {
            dav_node_id: pdf_id,
            page_number: 1,
        }]
    );
    test.teardown().await;
}

/// Item 4 (d): Cancelling a scheduled organization deletion re-enqueues eligible org sources.
#[tokio::test]
async fn org_deletion_cancel_requeues_embeddings() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_org_cancel").await;
    let (org_b, ws_b) = common::organization(&test.store, "Cancelable Emb Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    store_b
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_b}', '{alice}', 'admin', {})",
            time_sql(T0)
        ))
        .await
        .expect("alice admin of org_b");
    common::works_in(&store_b, &ws_b, &alice).await;

    let mut board = Container {
        id: new_id(),
        workspace_id: ws_b.clone(),
        visibility: ContainerVisibility::Open,
        title: "OrgB".to_owned(),
        ..Container::default()
    };
    store_b
        .insert_container(&mut board, &alice)
        .await
        .expect("board");
    let card_b = crate::attachment_search::insert_card_with_files(
        &store_b,
        &board.id,
        &alice,
        "orgb",
        "body",
        &[],
    )
    .await
    .id;
    let file_b = crate::attachment_search::save_doc_file(
        &store_b, &org_b, &board.id, "orgb.txt", "orgb.txt", ".txt", "orgb doc",
    )
    .await
    .id;

    activate_emb(&store_b, &org_b, &emb_model("org-cancel-v1")).await;
    let asked = store_b
        .ask_org_deletion(&alice, "Cancelable Emb Org", T0, T0 + 86_400_000)
        .await
        .expect("ask deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)), "{asked:?}");
    assert!(
        take_all(&store_b, &org_b).await.is_empty(),
        "deletion-pending org jobs must be dropped at claim time"
    );
    assert_eq!(job_count(&test, &org_b).await, 0);

    assert!(
        store_b
            .cancel_org_deletion(&alice, T0 + 1_000)
            .await
            .expect("cancel deletion"),
        "cancel_org_deletion must succeed"
    );
    let after_cancel: Vec<EmbeddingSource> = take_all(&store_b, &org_b)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(
        after_cancel.contains(&EmbeddingSource::Block(card_b)),
        "{after_cancel:?}"
    );
    assert!(
        after_cancel.contains(&EmbeddingSource::File(file_b)),
        "{after_cancel:?}"
    );
    test.teardown().await;
}

async fn seed_ineligible_claim_sources(
    test: &TestStore,
    live_ws: &str,
    trash_ws: &str,
    alice: &str,
) -> String {
    let _ = seed_board_with_doc(test, live_ws, alice, BoardFlavor::Template, "ctpl").await;

    let mut builtin = Container {
        id: new_id(),
        workspace_id: live_ws.to_owned(),
        visibility: ContainerVisibility::Open,
        title: "Builtin".to_owned(),
        ..Container::default()
    };
    test.insert_container(&mut builtin, alice)
        .await
        .expect("builtin board");
    test.execute_unchecked(&format!(
        "UPDATE containers SET is_builtin = true WHERE id = '{}'",
        builtin.id
    ))
    .await
    .expect("mark builtin");
    let _ = crate::attachment_search::insert_card_with_files(
        test,
        &builtin.id,
        alice,
        "builtin card",
        "body",
        &[],
    )
    .await;
    let _ = crate::attachment_search::save_doc_file(
        test,
        &test.org_id,
        &builtin.id,
        "builtin.txt",
        "builtin.txt",
        ".txt",
        "builtin text",
    )
    .await;

    let mut trip = Container {
        id: new_id(),
        workspace_id: live_ws.to_owned(),
        kind: ContainerKind::Trip,
        visibility: ContainerVisibility::Open,
        title: "Claim Trip".to_owned(),
        ..Container::default()
    };
    test.insert_container(&mut trip, alice).await.expect("trip");
    let mut trip_note = Block {
        id: new_id(),
        container_id: trip.id.clone(),
        block_type: BlockType::Page,
        title: "Claim Trip Note".to_owned(),
        body: Some(plain_body("trip body")),
        fields: note_field_map(TripSectionKind::Overview, None),
        ..Block::default()
    };
    test.insert_block(&mut trip_note, alice)
        .await
        .expect("trip note");
    let _ = crate::attachment_search::save_doc_file(
        test,
        &test.org_id,
        &trip.id,
        "trip.txt",
        "trip.txt",
        ".txt",
        "trip doc",
    )
    .await;

    let _ = seed_board_with_doc(test, trash_ws, alice, BoardFlavor::Live, "ctws").await;
    let trash_root = test
        .ensure_workspace_root(trash_ws, alice)
        .await
        .expect("trash dav root");
    let _ = upload_indexed_pdf(test, &trash_root.id, "ctws.pdf", alice, 51, "tws page").await;
    assert_eq!(
        test.trash_workspace(trash_ws, alice)
            .await
            .expect("trash ws"),
        WorkspaceTrashing::Done,
        "workspace containing seeded sources must trash cleanly"
    );

    let live_root = test
        .ensure_workspace_root(live_ws, alice)
        .await
        .expect("live dav root");
    let del_pdf = upload_indexed_pdf(test, &live_root.id, "cdel.pdf", alice, 52, "del page").await;
    test.delete_dav_node(&del_pdf, alice, &DavWriteGuard::default())
        .await
        .expect("trash pdf");
    live_root.id
}

/// Item 5: Directly verifies every claim-time `source_text` exclusion in
/// `embeddings/jobs.rs:323-361` by activating the model FIRST so DB triggers enqueue
/// jobs for templates, builtins, trips, trashed workspaces, trashed DAV nodes, and
/// soft-deleted orgs, then asserting `take_all` returns none and deletes their queue rows.
#[tokio::test]
async fn claim_time_source_text_excludes_and_deletes_ineligible_jobs() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_claim_alice").await;
    activate_emb(&test, &test.org_id, &emb_model("claim-v1")).await;
    let _ = take_all(&test, &test.org_id).await;
    assert_eq!(job_count(&test, &test.org_id).await, 0);

    let live_ws = common::workspace_of(&test, &[&alice]).await;
    let trash_ws = common::workspace_of(&test, &[&alice]).await;
    let live_root_id = seed_ineligible_claim_sources(&test, &live_ws, &trash_ws, &alice).await;

    assert_eq!(
        job_count(&test, &test.org_id).await,
        10,
        "triggers must have enqueued all 10 ineligible sources"
    );
    let taken = take_all(&test, &test.org_id).await;
    assert!(taken.is_empty(), "none may be claimed: {taken:?}");
    assert_eq!(
        job_count(&test, &test.org_id).await,
        0,
        "claim-time drop must delete every ineligible job row"
    );

    let _ = seed_board_with_doc(&test, &live_ws, &alice, BoardFlavor::Live, "corg").await;
    let _ = upload_indexed_pdf(&test, &live_root_id, "corg.pdf", &alice, 53, "org page").await;
    assert_eq!(job_count(&test, &test.org_id).await, 3);
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET deleted_at = {} WHERE id = '{}'",
            time_sql(T0),
            test.org_id
        ))
        .await
        .expect("soft-delete org");
    let taken_org = take_all(&test, &test.org_id).await;
    assert!(taken_org.is_empty(), "soft-deleted org jobs must not claim");
    assert_eq!(job_count(&test, &test.org_id).await, 0);
    test.teardown().await;
}

async fn assert_dav_restore_and_model_switch_requeue(
    test: &TestStore,
    ws: &str,
    root_id: &str,
    alice: &str,
    done: (&str, &str, &str),
) {
    let (card_done, file_done, pdf_done) = done;
    let pdf_dav_missing =
        upload_indexed_pdf(test, root_id, "davmiss.pdf", alice, 63, "dav miss").await;
    for id in [pdf_done, &pdf_dav_missing] {
        test.delete_dav_node(id, alice, &DavWriteGuard::default())
            .await
            .expect("trash dav pdf");
    }
    assert!(
        take_all(test, &test.org_id).await.is_empty(),
        "trashed DAV nodes must not be claimed"
    );
    for id in [pdf_done, &pdf_dav_missing] {
        let out = test
            .restore_deleted_dav_node(
                DavTrashTarget::Workspace {
                    workspace_id: ws,
                    also_personal_of: None,
                },
                id,
            )
            .await
            .expect("restore dav pdf");
        assert!(
            matches!(out, DavRestoreOutcome::Restored(_)),
            "DAV restore must succeed"
        );
    }
    let after_dav: Vec<EmbeddingSource> = take_all(test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert_eq!(
        after_dav,
        vec![EmbeddingSource::Page {
            dav_node_id: pdf_dav_missing,
            page_number: 1,
        }],
        "DAV restore must skip already-embedded pdf_done and queue pdf_dav_missing"
    );

    assert_eq!(
        test.trash_workspace(ws, alice)
            .await
            .expect("trash ws before model switch"),
        WorkspaceTrashing::Done,
        "workspace must trash cleanly before model switch"
    );
    let rev = test.org_embeddings().await.expect("read rev").revision;
    let v2 = emb_model("n2-v2");
    assert!(
        test.activate_embeddings(Some(&v2), rev)
            .await
            .expect("switch to v2"),
        "switching active model to v2 must succeed"
    );
    test.restore_workspace(ws, alice)
        .await
        .expect("restore after model switch");
    let after_switch: Vec<EmbeddingSource> = take_all(test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(
        after_switch.contains(&EmbeddingSource::Block(card_done.to_owned())),
        "stale-model block must re-queue on restore"
    );
    assert!(
        after_switch.contains(&EmbeddingSource::File(file_done.to_owned())),
        "stale-model file must re-queue on restore"
    );
    assert!(
        after_switch.contains(&EmbeddingSource::Page {
            dav_node_id: pdf_done.to_owned(),
            page_number: 1,
        }),
        "stale-model page must re-queue on restore"
    );
}

/// N2: Restoring a workspace or DAV file skips sources that already have vectors for the
/// active `(provider, model, dimensions)`, re-queues sources missing current-model vectors,
/// and re-queues sources whose existing vectors belong to a different model.
#[tokio::test]
async fn restore_workspace_and_dav_skip_sources_with_current_vectors() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_n2_ws").await;
    let v1 = emb_model("n2-v1");
    activate_emb(&test, &test.org_id, &v1).await;
    let _ = take_all(&test, &test.org_id).await;

    let ws = common::workspace_of(&test, &[&alice]).await;
    let root = test
        .ensure_workspace_root(&ws, &alice)
        .await
        .expect("dav root");
    let (card_done, file_done) =
        seed_board_with_doc(&test, &ws, &alice, BoardFlavor::Live, "done").await;
    let pdf_done = upload_indexed_pdf(&test, &root.id, "done.pdf", &alice, 61, "done page").await;

    let initial_jobs = take_all(&test, &test.org_id).await;
    assert_eq!(initial_jobs.len(), 3);
    for job in &initial_jobs {
        assert_eq!(
            embed_job(&test, &test.org_id, job, &v1, &[1]).await,
            Written::Written
        );
    }
    assert_eq!(job_count(&test, &test.org_id).await, 0);

    let (card_missing, file_missing) =
        seed_board_with_doc(&test, &ws, &alice, BoardFlavor::Live, "miss").await;
    let pdf_missing =
        upload_indexed_pdf(&test, &root.id, "miss.pdf", &alice, 62, "missing page").await;

    assert_eq!(
        test.trash_workspace(&ws, &alice).await.expect("trash ws"),
        WorkspaceTrashing::Done
    );
    assert!(take_all(&test, &test.org_id).await.is_empty());
    assert_eq!(job_count(&test, &test.org_id).await, 0);

    test.restore_workspace(&ws, &alice)
        .await
        .expect("restore ws");
    let restored: Vec<EmbeddingSource> = take_all(&test, &test.org_id)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(restored.contains(&EmbeddingSource::Block(card_missing)));
    assert!(restored.contains(&EmbeddingSource::File(file_missing)));
    assert!(restored.contains(&EmbeddingSource::Page {
        dav_node_id: pdf_missing,
        page_number: 1,
    }));
    assert!(!restored.contains(&EmbeddingSource::Block(card_done.clone())));
    assert!(!restored.contains(&EmbeddingSource::File(file_done.clone())));
    assert!(!restored.contains(&EmbeddingSource::Page {
        dav_node_id: pdf_done.clone(),
        page_number: 1,
    }));

    assert_dav_restore_and_model_switch_requeue(
        &test,
        &ws,
        &root.id,
        &alice,
        (&card_done, &file_done, &pdf_done),
    )
    .await;
    test.teardown().await;
}

/// N2: Cancelling a scheduled organization deletion skips sources that already have
/// current-model vectors while re-queueing sources missing them.
#[tokio::test]
async fn org_deletion_cancel_skips_sources_with_current_vectors() {
    let test = common::setup().await;
    let alice = admin(&test, "emb_n2_org").await;
    let (org_b, ws_b) = common::organization(&test.store, "Skip Vec Org").await;
    let store_b = test.for_org(&org_b).expect("org_b handle");
    store_b
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_b}', '{alice}', 'admin', {})",
            time_sql(T0)
        ))
        .await
        .expect("alice admin of org_b");
    common::works_in(&store_b, &ws_b, &alice).await;

    let v1 = emb_model("n2-org-v1");
    activate_emb(&store_b, &org_b, &v1).await;
    let _ = take_all(&store_b, &org_b).await;

    let mut board = Container {
        id: new_id(),
        workspace_id: ws_b.clone(),
        visibility: ContainerVisibility::Open,
        title: "SkipVec".to_owned(),
        ..Container::default()
    };
    store_b
        .insert_container(&mut board, &alice)
        .await
        .expect("board");
    let card_done = crate::attachment_search::insert_card_with_files(
        &store_b,
        &board.id,
        &alice,
        "done",
        "body",
        &[],
    )
    .await
    .id;
    let file_done = crate::attachment_search::save_doc_file(
        &store_b, &org_b, &board.id, "done.txt", "done.txt", ".txt", "done doc",
    )
    .await
    .id;
    let jobs = take_all(&store_b, &org_b).await;
    assert_eq!(jobs.len(), 2);
    for job in &jobs {
        assert_eq!(
            embed_job(&store_b, &org_b, job, &v1, &[1]).await,
            Written::Written
        );
    }

    let card_missing = crate::attachment_search::insert_card_with_files(
        &store_b,
        &board.id,
        &alice,
        "miss",
        "body",
        &[],
    )
    .await
    .id;
    let file_missing = crate::attachment_search::save_doc_file(
        &store_b, &org_b, &board.id, "miss.txt", "miss.txt", ".txt", "miss doc",
    )
    .await
    .id;

    let asked = store_b
        .ask_org_deletion(&alice, "Skip Vec Org", T0, T0 + 86_400_000)
        .await
        .expect("ask deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)));
    assert!(take_all(&store_b, &org_b).await.is_empty());
    assert_eq!(job_count(&test, &org_b).await, 0);

    assert!(
        store_b
            .cancel_org_deletion(&alice, T0 + 1_000)
            .await
            .expect("cancel deletion")
    );
    let after_cancel: Vec<EmbeddingSource> = take_all(&store_b, &org_b)
        .await
        .into_iter()
        .map(|j| j.source)
        .collect();
    assert!(after_cancel.contains(&EmbeddingSource::Block(card_missing)));
    assert!(after_cancel.contains(&EmbeddingSource::File(file_missing)));
    assert!(!after_cancel.contains(&EmbeddingSource::Block(card_done)));
    assert!(!after_cancel.contains(&EmbeddingSource::File(file_done)));
    test.teardown().await;
}

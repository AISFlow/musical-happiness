//! Regression tests for [`fvoci_store::Store::delete_unreferenced_file`] protecting files
//! referenced by live blocks, trashed blocks, kept body-version history (`in_block = false`),
//! and ELN wiki revision seals (`wiki_revision_seal_files`), while deleting truly
//! unreferenced files cleanly.

use fvoci_model::wiki_seal::SealedAttachment;
use fvoci_model::{BlockPatch, BodyChange, new_id, sha256_hex};
use fvoci_store::DeleteFileOutcome;
use fvoci_store::wiki_seals::{CreateSealOutcome, NewRevisionSeal};

use crate::body_versions::{board_with_files, body_showing, card_with};
use crate::common;
use crate::wiki_seals::{create_wiki_page_v1, file_record};

#[tokio::test]
async fn file_refs_delete_protects_live_trash_and_version_history_refs() {
    let test = common::setup().await;
    let user_id = common::user(&test, "deleter").await;
    let board_id = board_with_files(
        &test,
        &user_id,
        &["live.png", "trashed.png", "history.png", "orphan.png"],
    )
    .await;

    // 1) Live block reference -> Referenced.
    let _live_card = card_with(
        &test,
        &board_id,
        body_showing("uses live", &["live.png"]),
        &user_id,
    )
    .await;
    let live_res = test
        .delete_unreferenced_file(&board_id, "live.png", None)
        .await
        .expect("delete live check");
    assert_eq!(live_res, DeleteFileOutcome::Referenced, "live block ref");

    // 2) Trashed block (`deleted_blocks`, keeping `file_refs`) -> Referenced.
    let trash_card = card_with(
        &test,
        &board_id,
        body_showing("will be trashed", &["trashed.png"]),
        &user_id,
    )
    .await;
    test.delete_block(&trash_card, &user_id)
        .await
        .expect("trash card");
    let trash_res = test
        .delete_unreferenced_file(&board_id, "trashed.png", None)
        .await
        .expect("delete trashed check");
    assert_eq!(
        trash_res,
        DeleteFileOutcome::Referenced,
        "trashed block ref must block hard deletion"
    );

    // 3) Version-history-only reference (`in_block = false` via `body_versions`) -> Referenced.
    let hist_card = card_with(
        &test,
        &board_id,
        body_showing("v1 has history image", &["history.png"]),
        &user_id,
    )
    .await;
    test.keep_body_version(&hist_card).await.expect("keep v1");
    let clear_patch = BlockPatch {
        body: body_showing("v2 removed image", &[]).map_or(BodyChange::Clear, BodyChange::Set),
        ..BlockPatch::default()
    };
    test.patch_block(&hist_card, &clear_patch, &user_id)
        .await
        .expect("patch v2");
    let hist_res = test
        .delete_unreferenced_file(&board_id, "history.png", None)
        .await
        .expect("delete history check");
    assert_eq!(
        hist_res,
        DeleteFileOutcome::Referenced,
        "version-history ref (in_block = false) must block hard deletion"
    );

    // 4) Stale expected_version -> VersionMismatch; matching version -> Deleted, then NotFound.
    let stale_res = test
        .delete_unreferenced_file(&board_id, "orphan.png", Some(99))
        .await
        .expect("delete orphan stale version");
    assert_eq!(
        stale_res,
        DeleteFileOutcome::VersionMismatch,
        "mismatched expected_version must abort deletion"
    );
    let del_res = test
        .delete_unreferenced_file(&board_id, "orphan.png", Some(1))
        .await
        .expect("delete orphan");
    assert!(
        matches!(del_res, DeleteFileOutcome::Deleted { .. }),
        "expected Deleted, got {del_res:?}"
    );
    let again = test
        .delete_unreferenced_file(&board_id, "orphan.png", None)
        .await
        .expect("delete orphan again");
    assert_eq!(again, DeleteFileOutcome::NotFound);

    test.teardown().await;
}

#[tokio::test]
async fn file_refs_delete_protects_eln_revision_seal_files() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sealer").await;
    let (wiki_id, page_id, version) =
        create_wiki_page_v1(&test, &test.workspace_id, &user_id, "ELN Wiki", "protocol").await;

    let sealed_file = file_record(&wiki_id, "7sealed.csv");
    test.save_file_record(&sealed_file)
        .await
        .expect("save sealed file");

    // Seal references `sealed_file` directly via `wiki_revision_seal_files` with zero `file_refs`.
    let attachment = SealedAttachment {
        name: sealed_file.stored_name.clone(),
        file_id: sealed_file.id.clone(),
        file_version: 1,
        blob_id: None,
        sha256: sha256_hex(b"assay-data"),
    };
    let outcome = test
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &sha256_hex(b"protocol"),
            attachments: &[attachment],
            sealed_by: &user_id,
            sealed_at: 1_765_000_000_000,
            note: "ELN seal",
        })
        .await
        .expect("create seal");
    assert!(
        matches!(outcome, CreateSealOutcome::Created(_)),
        "{outcome:?}"
    );

    let res = test
        .delete_unreferenced_file(&wiki_id, &sealed_file.stored_name, None)
        .await
        .expect("delete sealed file check");
    assert_eq!(
        res,
        DeleteFileOutcome::Referenced,
        "wiki_revision_seal_files must block hard deletion even with zero file_refs"
    );

    test.teardown().await;
}

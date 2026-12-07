//! Store tests for immutable ELN wiki revision seals, reviewer/PI counter-signs,
//! immutability trigger matrix (refusing UPDATE/DELETE while permitting PIPA org cascade),
//! and pruning protection for sealed revisions.

use fvoci_model::wiki_seal::compute_revision_seal_digest;
use fvoci_model::{
    Block, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind, ContainerVisibility,
    new_id,
};
use fvoci_store::wiki_seals::{
    AddSignOffOutcome, CreateSealOutcome, NewRevisionSeal, NewSealSignOff,
};
use fvoci_store::{Store, StoreError};

use crate::common;

fn doc_body(text: &str) -> Body {
    Body::from_stored(serde_json::json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    }))
}

fn is_restrict_violation(err: &StoreError) -> bool {
    match err {
        StoreError::Database(db) => db
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .is_some_and(|code| code == "23001"),
        _ => false,
    }
}

async fn create_wiki_page_v1(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    title: &str,
    body_text: &str,
) -> (String, String, i64) {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: title.to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut wiki, user_id)
        .await
        .expect("wiki created");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Protocol 1".to_owned(),
        body: Some(doc_body(body_text)),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut page), user_id).await;
    let version = store
        .keep_body_version(&page.id)
        .await
        .expect("keep version 1")
        .expect("version 1 created");
    (wiki.id, page.id, version)
}

/// Seeds one `wiki_revision_seals` row and one `wiki_revision_seal_signoffs` row in
/// `store`'s organization for `what_two_organizations_store_stays_apart_in_every_table`.
pub(crate) async fn seed_for_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    let (wiki_id, page_id, version) = create_wiki_page_v1(
        store,
        workspace_id,
        user_id,
        "ELN Tenancy Wiki",
        "Initial experimental observation.",
    )
    .await;
    let seal_id = new_id();
    let digest =
        compute_revision_seal_digest("Initial experimental observation.", &[], 1000, user_id);
    let outcome = store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &seal_id,
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachment_digests: &[],
            sealed_by: user_id,
            sealed_at: 1000,
            note: "Initial seal",
        })
        .await
        .expect("seal stored");
    assert!(
        matches!(outcome, CreateSealOutcome::Created(_)),
        "expected Created, got {outcome:?}"
    );
    let signoff = store
        .add_wiki_revision_seal_signoff(&NewSealSignOff {
            id: &new_id(),
            seal_id: &seal_id,
            reviewer_id: user_id,
            signed_at: 2000,
            note: "PI verified",
        })
        .await
        .expect("signoff stored");
    assert!(
        matches!(signoff, AddSignOffOutcome::Signed(_)),
        "expected Signed, got {signoff:?}"
    );
}

async fn assert_seal_and_signoff_immutable(org_store: &Store, seal_id: &str, signoff_id: &str) {
    let upd_seal = org_store
        .execute_unchecked(&format!(
            "UPDATE wiki_revision_seals SET note = 'tampered' WHERE id = '{seal_id}'"
        ))
        .await
        .expect_err("UPDATE on sealed row must be refused");
    assert!(
        is_restrict_violation(&upd_seal),
        "expected 23001, got {upd_seal:?}"
    );
    let del_seal = org_store
        .execute_unchecked(&format!(
            "DELETE FROM wiki_revision_seals WHERE id = '{seal_id}'"
        ))
        .await
        .expect_err("DELETE on sealed row while org exists must be refused");
    assert!(
        is_restrict_violation(&del_seal),
        "expected 23001, got {del_seal:?}"
    );
    let upd_sign = org_store
        .execute_unchecked(&format!(
            "UPDATE wiki_revision_seal_signoffs SET note = 'tampered' WHERE id = '{signoff_id}'"
        ))
        .await
        .expect_err("UPDATE on sign-off row must be refused");
    assert!(
        is_restrict_violation(&upd_sign),
        "expected 23001, got {upd_sign:?}"
    );
    let del_sign = org_store
        .execute_unchecked(&format!(
            "DELETE FROM wiki_revision_seal_signoffs WHERE id = '{signoff_id}'"
        ))
        .await
        .expect_err("DELETE on sign-off row while org exists must be refused");
    assert!(
        is_restrict_violation(&del_sign),
        "expected 23001, got {del_sign:?}"
    );
}

#[tokio::test]
async fn trigger_matrix_blocks_update_and_delete_but_allows_pipa_org_cascade() {
    let test = common::setup().await;
    let (org_id, workspace_id) = common::organization(&test, "ELN Lab").await;
    let org_store = test.for_org(&org_id).expect("org store");
    let author_id = common::user(&org_store, "researcher").await;
    let pi_id = common::user(&org_store, "pi_reviewer").await;

    let (wiki_id, page_id, version) = create_wiki_page_v1(
        &org_store,
        &workspace_id,
        &author_id,
        "Lab Notebook",
        "Measurement 42.0",
    )
    .await;

    let seal_id = new_id();
    let digest =
        compute_revision_seal_digest("Measurement 42.0", &[], 1_765_000_000_000, &author_id);
    let created = org_store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &seal_id,
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachment_digests: &[],
            sealed_by: &author_id,
            sealed_at: 1_765_000_000_000,
            note: "Signed lab run",
        })
        .await
        .expect("seal created");
    assert!(
        matches!(created, CreateSealOutcome::Created(_)),
        "expected Created, got {created:?}"
    );

    let dup = org_store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachment_digests: &[],
            sealed_by: &author_id,
            sealed_at: 1_765_000_000_001,
            note: "Dup",
        })
        .await
        .expect("dup returns AlreadySealed");
    assert_eq!(dup, CreateSealOutcome::AlreadySealed, "duplicate seal");

    let signoff_id = new_id();
    let signed = org_store
        .add_wiki_revision_seal_signoff(&NewSealSignOff {
            id: &signoff_id,
            seal_id: &seal_id,
            reviewer_id: &pi_id,
            signed_at: 1_765_000_005_000,
            note: "Checked calibration",
        })
        .await
        .expect("signoff created");
    assert!(
        matches!(signed, AddSignOffOutcome::Signed(_)),
        "expected Signed, got {signed:?}"
    );

    assert_seal_and_signoff_immutable(&org_store, &seal_id, &signoff_id).await;

    // 5. PIPA statutory organization cascade erasure MUST succeed and remove both rows
    // (mirroring `account_erasure::remove_organization`: workspaces first, then org).
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET default_workspace_id = NULL WHERE id = '{org_id}'"
        ))
        .await
        .expect("clear default_workspace_id");
    test.system()
        .execute_unchecked(&format!(
            "DELETE FROM blocks WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("remove org blocks");
    test.system()
        .execute_unchecked(&format!(
            "DELETE FROM containers WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("remove org containers");
    test.system()
        .execute_unchecked(&format!(
            "DELETE FROM workspaces WHERE org_id = '{org_id}'"
        ))
        .await
        .expect("remove org workspaces");
    test.system()
        .execute_unchecked(&format!("DELETE FROM organizations WHERE id = '{org_id}'"))
        .await
        .expect("PIPA org cascade delete must succeed past immutability trigger");

    let remaining_seals: i64 = test
        .system()
        .count_rows("wiki_revision_seals")
        .await
        .expect("count seals");
    let remaining_signoffs: i64 = test
        .system()
        .count_rows("wiki_revision_seal_signoffs")
        .await
        .expect("count signoffs");
    assert_eq!(remaining_seals, 0, "cascaded seal removed");
    assert_eq!(remaining_signoffs, 0, "cascaded signoff removed");

    test.teardown().await;
}

#[tokio::test]
async fn sealed_body_versions_are_never_pruned_by_count_or_byte_limits() {
    let test = common::setup().await;
    test.set_body_versions_kept(2);
    test.set_body_versions_max_bytes(200);
    let user_id = common::user(&test, "pruner").await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: "ELN Prune Guard".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user_id)
        .await
        .expect("wiki");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Page".to_owned(),
        body: Some(doc_body("v1 sealed content")),
        ..Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut page), &user_id).await;
    let v1 = test
        .keep_body_version(&page.id)
        .await
        .expect("keep v1")
        .expect("v1");
    let digest = compute_revision_seal_digest("v1 sealed content", &[], 1000, &user_id);
    let sealed = test
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki.id,
            block_id: &page.id,
            version: v1,
            content_sha256: &digest,
            attachment_digests: &[],
            sealed_by: &user_id,
            sealed_at: 1000,
            note: "Protected",
        })
        .await
        .expect("seal v1");
    assert!(
        matches!(sealed, CreateSealOutcome::Created(_)),
        "expected Created, got {sealed:?}"
    );

    // Write 4 more large revisions to trigger both count (kept=2) and byte-budget pruning.
    for idx in 2..=5 {
        let big = format!("v{idx} {}", "x".repeat(300));
        test.patch_block(
            &page.id,
            &BlockPatch {
                body: BodyChange::Set(doc_body(&big)),
                ..BlockPatch::default()
            },
            &user_id,
        )
        .await
        .expect("patch body");
    }

    let kept = test.body_versions(&page.id).await.expect("list versions");
    assert!(
        kept.iter().any(|v| v.version == v1),
        "sealed revision v1 must survive count and byte-budget pruning: {kept:?}"
    );
    assert!(
        test.body_version(&page.id, v1)
            .await
            .expect("read v1")
            .is_some(),
        "sealed revision v1 body remains readable"
    );

    test.teardown().await;
}

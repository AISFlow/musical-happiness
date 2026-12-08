//! Store integration tests for Wave 27A:
//! - Soft-delete WebDAV Trash (quota-counted until purged, parent/name restore validation,
//!   manual purge, workspace empty-trash merging DAV + container blob deltas, and
//!   entitlement-driven automatic retention purge)
//! - Immediate statutory organization hard-purge (`delete_organization_immediately`)
//! - Signup Valve state + waitlist persistence/erasure + native feedback submissions.

use fvoci_model::feedback::{FeedbackCategory, ValidatedFeedback};
use fvoci_model::signup_valve::SignupValve;
use fvoci_model::{
    BlobKey, ContainerKind, ContainerKinds, EntitlementGrantRequest, EntitlementMode,
    EntitlementOverrides, OperatorAuditChannel, OperatorAuditOutcome, OrgRole,
    PrivacyDestructionKind, Sha256Digest, Tier, new_id,
};
use fvoci_store::dav::{CommitDavUploaded, DavRestoreOutcome, DavTrashTarget};
use fvoci_store::{
    NewOperatorAudit, OrgErasureOutcome, Paging, PlanGrant, PlanGrantOutcome, RegisterQuery, Tenant,
};
use serde_json::json;

use crate::common::{self, TestStore};
use crate::dav::FREE;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn sample_audit<'a>(actor: &'a str, action: &'a str, now: i64) -> NewOperatorAudit<'a> {
    NewOperatorAudit {
        actor_user_id: Some(actor),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "127.0.0.1",
        user_agent: "store-test",
        action,
        subject_user_id: None,
        target_org_id: None,
        reason: "integration test",
        outcome: OperatorAuditOutcome::Succeeded,
        detail: json!({}),
        created_at: now,
    }
}

async fn upload_dav(
    store: &fvoci_store::Store,
    parent_id: &str,
    user_id: &str,
    name: &str,
    byte: u8,
    size: i64,
) -> (String, String) {
    let sha = Sha256Digest::from([byte; 32]);
    let expires = store.now_millis() + 60_000;
    let blob_id = new_id();
    store
        .mark_writing(&BlobKey::for_id(&blob_id), expires)
        .await
        .expect("mark writing");
    let res = store
        .reserve_storage(size, 10_000_000, expires)
        .await
        .expect("reserve storage");
    let committed = store
        .commit_dav_uploaded_blob(CommitDavUploaded {
            parent_id,
            name,
            content_type: "text/plain",
            actor_id: user_id,
            mtime: None,
            new_blob_id: &blob_id,
            sha256: sha,
            size,
            reservation_id: &res.id,
            cap: 10_000_000,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("commit dav upload");
    (committed.node.id, committed.node.blob_id.expect("blob id"))
}

#[tokio::test]
async fn dav_soft_delete_retains_quota_validates_restore_and_purges_zeroed_blobs() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_trash_user").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let dir = test
        .create_dav_collection(&root.id, "papers", &user, None, &[], &FREE)
        .await
        .expect("mkcol");
    let (file_id, blob_id) = upload_dav(&test, &dir.id, &user, "notes.txt", 0x33, 2048).await;

    test.delete_dav_node(&file_id, &user, &FREE)
        .await
        .expect("soft-delete file");
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        2048,
        "soft-deleted DAV file remains counted in org_storage.used_bytes"
    );
    assert_eq!(
        test.blob_ref_count(&blob_id).await.expect("rc"),
        Some(1),
        "blob ref_count stays 1 while in Trash"
    );
    assert!(
        test.get_dav_node(&file_id).await.expect("get").is_none(),
        "trashed node is hidden from active get_dav_node"
    );

    test.delete_dav_node(&dir.id, &user, &FREE)
        .await
        .expect("soft-delete dir");
    let target = DavTrashTarget::Personal(&user);
    assert_eq!(
        test.restore_deleted_dav_node(target, &file_id)
            .await
            .expect("restore child"),
        DavRestoreOutcome::ParentInTrash,
        "child cannot be restored while its parent is still in Trash"
    );
    assert!(
        matches!(
            test.restore_deleted_dav_node(target, &dir.id)
                .await
                .expect("restore dir"),
            DavRestoreOutcome::Restored(_)
        ),
        "parent folder restores cleanly"
    );
    let (conflict_id, _) = upload_dav(&test, &dir.id, &user, "notes.txt", 0x44, 512).await;
    assert_eq!(
        test.restore_deleted_dav_node(target, &file_id)
            .await
            .expect("restore conflicting file"),
        DavRestoreOutcome::NameConflict,
        "restore refuses to overwrite a live sibling sharing the same name"
    );

    let purged = test
        .purge_deleted_dav_node(target, &file_id)
        .await
        .expect("purge file")
        .expect("file existed in trash");
    assert_eq!(
        purged.zeroed_blob_paths,
        vec![BlobKey::for_id(&blob_id)],
        "manual purge returns zeroed blob key for post-commit object deletion"
    );
    assert_eq!(
        test.blob_ref_count(&blob_id).await.expect("rc"),
        None,
        "purged blob row deleted at ref_count 0"
    );
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        512,
        "only the live sibling's bytes remain counted"
    );
    assert!(
        test.get_dav_node(&conflict_id)
            .await
            .expect("get live")
            .is_some(),
        "live sibling stays intact"
    );
    test.teardown().await;
}

async fn grant_tier(test: &TestStore, op: &str, org_id: &str, tier: Tier, now: i64) {
    let req = EntitlementGrantRequest {
        tier: Some(tier),
        overrides: EntitlementOverrides::default(),
        reason: format!("set {tier}"),
        ..EntitlementGrantRequest::default()
    }
    .checked()
    .expect("valid grant");
    let mut a = sample_audit(op, "grant_org_entitlements", now);
    a.target_org_id = Some(org_id);
    let out = test
        .for_org(org_id)
        .expect("org")
        .grant_plan(&PlanGrant {
            grant: &req,
            granted_by: Some(op),
            audit: &a,
        })
        .await
        .expect("grant");
    assert!(
        matches!(out, PlanGrantOutcome::Granted(_)),
        "expected Granted, got {out:?}"
    );
}

#[tokio::test]
async fn dav_auto_purge_respects_entitlement_trash_retention_days() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let unset = test.scoped(Tenant::Unset);
    let owner = common::user(&test, "ret_owner").await;
    let (free_org, _) = common::organization(&unset, "FreeOrg").await;
    let (ent_org, _) = common::organization(&unset, "EnterpriseOrg").await;
    let now = 2_000_000_000_000_i64;
    let t0 = now - 10 * DAY_MS;
    grant_tier(&test, &owner, &free_org, Tier::Free, t0).await;
    grant_tier(&test, &owner, &ent_org, Tier::Enterprise, t0).await;

    let mut free_blob = String::new();
    let mut ent_file = String::new();
    for (org_id, byte, is_free) in [(&free_org, 0x61_u8, true), (&ent_org, 0x62_u8, false)] {
        let scoped = test.for_org(org_id).expect("scoped");
        scoped
            .add_organization_member(&owner, OrgRole::Admin)
            .await
            .expect("join org");
        let root = scoped.ensure_personal_root(&owner).await.expect("root");
        let (fid, bid) = upload_dav(&scoped, &root.id, &owner, "old.bin", byte, 1024).await;
        scoped
            .delete_dav_node(&fid, &owner, &FREE)
            .await
            .expect("soft-delete");
        test.system()
            .execute_unchecked(&format!(
                "UPDATE dav_nodes SET deleted_at = to_timestamp({t0}::double precision / 1000.0) \
                 WHERE id = '{fid}'"
            ))
            .await
            .expect("stamp deleted_at");
        if is_free {
            free_blob = bid;
        } else {
            ent_file = fid;
        }
    }

    let purged = test
        .system()
        .purge_dav_trash_due(now, 30 * DAY_MS, 200)
        .await
        .expect("purge dav trash due");
    assert_eq!(
        purged.deleted_nodes, 1,
        "only FREE org's trashed file is purged"
    );
    assert_eq!(
        purged.zeroed_blob_paths,
        vec![BlobKey::for_id(&free_blob)],
        "FREE org's zeroed blob returned for post-commit delete"
    );
    let page = Paging {
        page: 0,
        per_page: std::num::NonZeroU32::new(50).expect("page size"),
    };
    let free_items = test
        .for_org(&free_org)
        .expect("free")
        .list_deleted_dav_nodes(DavTrashTarget::Personal(&owner), Some(page))
        .await
        .expect("list free");
    assert!(free_items.is_empty(), "FREE org's expired trash is gone");
    let ent_items = test
        .for_org(&ent_org)
        .expect("ent")
        .list_deleted_dav_nodes(DavTrashTarget::Personal(&owner), Some(page))
        .await
        .expect("list ent");
    assert_eq!(
        ent_items.len(),
        1,
        "ENTERPRISE keeps trashed file indefinitely"
    );
    assert_eq!(ent_items[0].id, ent_file, "enterprise item preserved");
    test.teardown().await;
}

#[tokio::test]
async fn immediate_org_hard_purge_and_empty_workspace_trash_free_blobs() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let admin = common::user(&test, "org_purge_admin").await;
    let (org_id, ws_id) = common::organization(&unset, "EphemeralLab").await;
    let scoped = test.for_org(&org_id).expect("org");
    scoped
        .add_organization_member(&admin, OrgRole::Admin)
        .await
        .expect("join org");
    let ws_root = scoped
        .ensure_workspace_root(&ws_id, &admin)
        .await
        .expect("ws root");
    let (f1, b1) = upload_dav(&scoped, &ws_root.id, &admin, "draft.pdf", 0x71, 4096).await;
    let (f2, b2) = upload_dav(&scoped, &ws_root.id, &admin, "live.pdf", 0x72, 2048).await;

    let mut board = fvoci_model::Container {
        id: new_id(),
        workspace_id: ws_id.clone(),
        kind: ContainerKind::Board,
        title: "Old board".to_owned(),
        ..fvoci_model::Container::default()
    };
    scoped
        .insert_container(&mut board, &admin)
        .await
        .expect("insert board");
    scoped
        .delete_container(&board.id, &admin)
        .await
        .expect("trash board");
    scoped
        .delete_dav_node(&f1, &admin, &FREE)
        .await
        .expect("trash f1");

    let emptied = scoped
        .empty_workspace_trash(
            &ws_id,
            None,
            ContainerKinds::EVERY,
            Some(DavTrashTarget::Workspace {
                workspace_id: &ws_id,
                also_personal_of: None,
            }),
        )
        .await
        .expect("empty trash");
    assert_eq!(emptied.purged_containers, 1, "one trashed board purged");
    assert_eq!(emptied.purged_files, 1, "one trashed DAV file purged");
    assert_eq!(
        emptied.zeroed_blob_paths,
        vec![BlobKey::for_id(&b1)],
        "empty workspace trash returns zeroed DAV blob"
    );
    assert_eq!(
        scoped.org_storage_counters().await.expect("cnt").used_bytes,
        2048,
        "only live.pdf remains counted after empty trash"
    );
    assert!(
        scoped.get_dav_node(&f2).await.expect("get f2").is_some(),
        "live.pdf untouched by empty trash"
    );

    let OrgErasureOutcome::Erased(removed) = scoped
        .delete_organization_immediately(&admin, test.now_millis())
        .await
        .expect("immediate org erase")
    else {
        panic!("expected Erased outcome");
    };
    assert_eq!(
        removed.purged.zeroed_blob_paths,
        vec![BlobKey::for_id(&b2)],
        "immediate org erasure returns live DAV blob for post-commit R2 delete"
    );
    let destructions = test
        .system()
        .list_privacy_destructions(RegisterQuery::default())
        .await
        .expect("destructions");
    assert!(
        destructions
            .entries
            .iter()
            .any(|e| e.kind == PrivacyDestructionKind::OrganizationErased),
        "organization erasure recorded in 0%-PII privacy_destruction_log"
    );
    test.teardown().await;
}

#[tokio::test]
async fn signup_valve_waitlist_and_feedback_lifecycle() {
    let test = common::setup().await;
    let user = common::user(&test, "feedback_user").await;
    let now = test.now_millis();

    assert_eq!(
        test.system()
            .signup_valve()
            .await
            .expect("default valve")
            .valve,
        SignupValve::Open,
        "default signup valve is open"
    );
    let a1 = sample_audit(&user, "update_signup_valve", now);
    let updated = test
        .system()
        .set_signup_valve(SignupValve::Waitlist, now, &a1)
        .await
        .expect("set waitlist");
    assert_eq!(updated.valve, SignupValve::Waitlist, "valve persisted");
    assert_eq!(updated.updated_at, Some(now), "updated_at recorded");

    let created = test
        .system()
        .join_waitlist("Waiter@Example.Edu", "Research lab", "ko", now)
        .await
        .expect("record waitlist");
    assert!(created, "first waitlist insert returns true");
    let dup = test
        .system()
        .join_waitlist("waiter@example.edu", "Research lab", "ko", now + 1000)
        .await
        .expect("duplicate waitlist");
    assert!(!dup, "case-insensitive duplicate insert is idempotent");

    let page = test
        .system()
        .list_waitlist(RegisterQuery::default())
        .await
        .expect("list waitlist");
    assert_eq!(page.total, 1, "one waitlist row stored");
    let entry_id = page.entries[0].id.clone();

    let a2 = sample_audit(&user, "erase_waitlist_entry", now + 2000);
    let erased = test
        .system()
        .erase_waitlist_entry(&entry_id, &user, now + 2000, &a2)
        .await
        .expect("erase waitlist");
    assert!(erased, "waitlist entry erased");
    let destructions = test
        .system()
        .list_privacy_destructions(RegisterQuery::default())
        .await
        .expect("destructions");
    assert!(
        destructions
            .entries
            .iter()
            .any(|e| e.kind == PrivacyDestructionKind::WaitlistErased),
        "waitlist erasure logged in privacy_destruction_log"
    );

    let fb = ValidatedFeedback {
        category: FeedbackCategory::Bug,
        summary: "Trash dialog shortcut".to_owned(),
        message: "Escape closes cleanly.".to_owned(),
        contact_email: "reply@example.edu".to_owned(),
    };
    let submitted = test
        .system()
        .create_feedback_submission(&user, &fb, now + 3000)
        .await
        .expect("create feedback");
    let fb_page = test
        .system()
        .list_feedback_submissions(RegisterQuery::default())
        .await
        .expect("list feedback");
    assert_eq!(fb_page.entries.len(), 1, "one feedback row listed");
    assert_eq!(fb_page.entries[0].id, submitted.id, "matching feedback id");
    let a3 = sample_audit(&user, "delete_feedback", now + 4000);
    assert!(
        test.system()
            .delete_feedback_submission(&submitted.id, &a3)
            .await
            .expect("delete feedback"),
        "operator feedback delete succeeds"
    );
    test.teardown().await;
}

//! Store integration tests for Wave 27A:
//! - Soft-delete WebDAV Trash (quota-counted until purged, parent/name restore validation,
//!   manual purge, workspace empty-trash merging DAV + container blob deltas, and
//!   entitlement-driven automatic retention purge)
//! - An organization's purge once its deletion was asked (`purge_organization`)
//! - Signup Valve state + waitlist persistence/erasure + native feedback submissions.

use fvoci_model::feedback::{FeedbackCategory, ValidatedFeedback};
use fvoci_model::signup_valve::SignupValve;
use fvoci_model::{
    BlobKey, ContainerKind, ContainerKinds, EntitlementGrantRequest, EntitlementMode,
    EntitlementOverrides, OperatorAuditChannel, OperatorAuditOutcome, OrgRole,
    PrivacyDestructionChannel, PrivacyDestructionKind, Sha256Digest, Tier, Upload, UploadPurpose,
    Workspace, new_id,
};
use fvoci_store::dav::{
    CommitDavUploaded, CopyDavParams, CopyMoveOutcome, DavRestoreOutcome, DavTrashTarget,
    MoveDavParams, PutEmptyDav,
};
use fvoci_store::{
    NewOperatorAudit, OrgDeletionAsked, OrgPurger, Paging, PlanGrant, PlanGrantOutcome,
    RegisterQuery, RemovedOrganization, Store, Tenant, subject_ref_hash,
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
        detail: json!({}).into(),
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

/// The names at the top of the personal Trash of `user`, sorted.
async fn trashed_names(test: &TestStore, user: &str) -> Vec<String> {
    let mut names: Vec<String> = test
        .list_deleted_dav_nodes(DavTrashTarget::Personal(user), None)
        .await
        .expect("trash")
        .into_iter()
        .map(|item| item.name)
        .collect();
    names.sort();
    names
}

/// `Overwrite: T` deletes the destination as `DELETE` does (RFC 4918 §9.8.4, §9.9.3):
/// into the Trash, with what was trashed under it before, keeping their references and
/// bytes until a purge. A sync client that replaces a folder by `MOVE` loses nothing the
/// user can still restore.
#[tokio::test]
async fn dav_overwrite_by_move_or_copy_sends_the_destination_to_the_trash() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_overwrite_user").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let docs = test
        .create_dav_collection(&root.id, "Docs", &user, None, &[], &FREE)
        .await
        .expect("mkcol Docs");
    let (report, report_blob) = upload_dav(&test, &docs.id, &user, "report.pdf", 0x61, 1000).await;
    let (_, kept_blob) = upload_dav(&test, &docs.id, &user, "kept.txt", 0x62, 300).await;
    test.delete_dav_node(&report, &user, &FREE)
        .await
        .expect("trash report.pdf");
    let tmp = test
        .create_dav_collection(&root.id, "Docs.tmp", &user, None, &[], &FREE)
        .await
        .expect("mkcol Docs.tmp");
    let (_, new_blob) = upload_dav(&test, &tmp.id, &user, "new.txt", 0x63, 200).await;

    let moved = test
        .move_dav_subtree(MoveDavParams {
            source_id: &tmp.id,
            dest_parent_id: &root.id,
            dest_name: "Docs",
            overwrite: true,
            actor_id: &user,
            guard: FREE,
        })
        .await
        .expect("move over Docs");
    let replaced = matches!(moved, CopyMoveOutcome::Done { created: false, .. });
    assert!(replaced, "the move replaced Docs");
    let trashed = trashed_names(&test, &user).await;
    assert_eq!(
        trashed,
        ["Docs", "report.pdf"],
        "Docs and what was in its trash"
    );
    for blob in [&report_blob, &kept_blob, &new_blob] {
        let rc = test.blob_ref_count(blob).await.expect("rc");
        assert_eq!(rc, Some(1), "every blob keeps its reference");
    }
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        1500,
        "what the move replaced is counted while it is in the Trash"
    );

    let other = test
        .create_dav_collection(&root.id, "Other", &user, None, &[], &FREE)
        .await
        .expect("mkcol Other");
    let (_, other_blob) = upload_dav(&test, &other.id, &user, "x.txt", 0x64, 100).await;
    let copied = test
        .copy_dav_subtree(CopyDavParams {
            source_id: &tmp.id,
            dest_parent_id: &root.id,
            dest_name: "Other",
            actor_id: &user,
            depth_zero: false,
            overwrite: true,
            storage_cap: 10_000_000,
            guard: FREE,
        })
        .await
        .expect("copy over Other");
    let replaced = matches!(copied, CopyMoveOutcome::Done { created: false, .. });
    assert!(replaced, "the copy replaced Other");
    let trashed = trashed_names(&test, &user).await;
    assert_eq!(trashed, ["Docs", "Other", "report.pdf"], "and Other");
    let rc = test.blob_ref_count(&other_blob).await.expect("rc");
    assert_eq!(rc, Some(1), "the replaced file keeps its reference");
    let rc = test.blob_ref_count(&new_blob).await.expect("rc");
    assert_eq!(rc, Some(2), "the copy adds a reference");
    assert_eq!(
        test.org_storage_counters().await.expect("cnt").used_bytes,
        1800,
        "the copy adds its bytes; what it replaced keeps its own in the Trash"
    );
    test.teardown().await;
}

/// A node comes back from the Trash with the modification time clients read and the
/// etag it had: neither the delete nor the restore changed its content.
#[tokio::test]
async fn dav_restore_keeps_the_modification_time_and_the_etag() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_restore_mtime_user").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let solo = test
        .put_dav_empty_resource(PutEmptyDav {
            parent_id: &root.id,
            name: "solo.txt",
            content_type: "text/plain",
            actor_id: &user,
            mtime: Some(1_700_000_000_000),
            reservation: None,
            complete_upload: None,
            guard: FREE,
        })
        .await
        .expect("put solo.txt")
        .node;
    test.delete_dav_node(&solo.id, &user, &FREE)
        .await
        .expect("trash solo.txt");
    let target = DavTrashTarget::Personal(&user);
    let DavRestoreOutcome::Restored(back) = test
        .restore_deleted_dav_node(target, &solo.id)
        .await
        .expect("restore solo.txt")
    else {
        panic!("solo.txt restores");
    };
    assert_eq!(
        back.updated_at, 1_700_000_000_000,
        "the client's mtime stays"
    );
    assert_eq!(back.etag, solo.etag, "the etag stays, as the content did");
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

/// Removes the organization of `scoped` for good, as its administrator `admin` asks to
/// delete it by its `name` and the housekeeping purges it once its wait ends at `now`.
async fn purged(scoped: &Store, admin: &str, name: &str, now: i64) -> RemovedOrganization {
    let asked = scoped
        .ask_org_deletion(admin, name, now, now)
        .await
        .expect("asked");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)), "{asked:?}");
    scoped
        .purge_organization(OrgPurger::Housekeeping, now)
        .await
        .expect("purged")
        .expect("the organization is removed")
}

#[tokio::test]
async fn org_purge_and_empty_workspace_trash_free_blobs() {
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

    let removed = purged(&scoped, &admin, "EphemeralLab", test.now_millis()).await;
    assert_eq!(
        removed.purged.zeroed_blob_paths,
        vec![BlobKey::for_id(&b2)],
        "the purge returns the live DAV blob for its delete after the commit"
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
            .any(|e| e.kind == PrivacyDestructionKind::OrgPurgedGrace),
        "the purge is recorded in the 0%-PII privacy_destruction_log"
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
    let erasure = destructions
        .entries
        .iter()
        .find(|e| e.kind == PrivacyDestructionKind::WaitlistErased)
        .expect("waitlist erasure logged in privacy_destruction_log");
    // Nothing derived from the address: a digest of it is found again by hashing a guess.
    let by_row = subject_ref_hash("waitlist", &entry_id);
    assert_eq!(
        erasure.subject_ref, by_row,
        "the digest is of the row's identifier"
    );
    for address in ["waiter@example.edu", "Waiter@Example.Edu"] {
        let guess = subject_ref_hash("waitlist", address);
        assert_ne!(erasure.subject_ref, guess, "no digest of the address");
    }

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

#[tokio::test]
async fn multi_workspace_org_purge_holds_lock_rank_and_frees_all_blobs() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let admin = common::user(&test, "multi_ws_org_admin").await;
    let (org_id, ws1) = common::organization(&unset, "MultiWsLab").await;
    let scoped = test.for_org(&org_id).expect("org");
    scoped
        .add_organization_member(&admin, OrgRole::Admin)
        .await
        .expect("join org");

    let ws2 = new_id();
    scoped
        .create_named_workspace(
            &Workspace {
                id: ws2.clone(),
                title: "Second Workspace".to_owned(),
                ..Workspace::default()
            },
            &admin,
        )
        .await
        .expect("create second workspace");

    // Seed boards + blocks + WebDAV files across BOTH workspaces + personal drive,
    // including a deduplicated blob shared across workspaces.
    let mut expected_blobs = Vec::new();
    for (ws, byte, file) in [(&ws1, 0x81_u8, "a.bin"), (&ws2, 0x82_u8, "b.bin")] {
        let mut board = fvoci_model::Container {
            id: new_id(),
            workspace_id: ws.clone(),
            kind: ContainerKind::Board,
            title: format!("Board {file}"),
            ..fvoci_model::Container::default()
        };
        scoped
            .insert_container(&mut board, &admin)
            .await
            .expect("insert board");
        let mut card = fvoci_model::Block {
            id: new_id(),
            container_id: board.id.clone(),
            block_type: fvoci_model::BlockType::Card,
            title: "Card".to_owned(),
            ..fvoci_model::Block::default()
        };
        scoped
            .insert_block(&mut card, &admin)
            .await
            .expect("insert card");
        let root = scoped
            .ensure_workspace_root(ws, &admin)
            .await
            .expect("root");
        let (_, b_unique) = upload_dav(&scoped, &root.id, &admin, file, byte, 1024).await;
        expected_blobs.push(BlobKey::for_id(&b_unique));
        let (_, b_shared) = upload_dav(&scoped, &root.id, &admin, "shared.bin", 0x83, 512).await;
        expected_blobs.push(BlobKey::for_id(&b_shared));
    }
    let personal_root = scoped.ensure_personal_root(&admin).await.expect("personal");
    let (_, b_personal) =
        upload_dav(&scoped, &personal_root.id, &admin, "mine.bin", 0x84, 256).await;
    expected_blobs.push(BlobKey::for_id(&b_personal));
    expected_blobs.sort_unstable();
    expected_blobs.dedup();

    let removed = purged(&scoped, &admin, "MultiWsLab", test.now_millis()).await;
    assert_eq!(
        removed.purged.zeroed_blob_paths, expected_blobs,
        "all blobs across both workspaces and personal drive are zeroed and returned"
    );
    test.teardown().await;
}

#[tokio::test]
async fn dav_auto_purge_skips_soft_deleted_workspaces_without_starving_active_orgs() {
    let test = common::setup().await;
    let unset = test.scoped(Tenant::Unset);
    let owner = common::user(&test, "starve_owner").await;
    let (org_a, _) = common::organization(&unset, "StarveOrgA").await;
    let (org_b, ws_b) = common::organization(&unset, "StarveOrgB").await;
    let now = 2_000_000_000_000_i64;
    let older = now - 60 * DAY_MS;
    let newer = now - 40 * DAY_MS;

    let scoped_a = test.for_org(&org_a).expect("org_a");
    scoped_a
        .add_organization_member(&owner, OrgRole::Admin)
        .await
        .expect("join a");
    let trashed_ws = new_id();
    scoped_a
        .create_named_workspace(
            &Workspace {
                id: trashed_ws.clone(),
                title: "TrashedWs".to_owned(),
                ..Workspace::default()
            },
            &owner,
        )
        .await
        .expect("create ws in org A");
    let root_a = scoped_a
        .ensure_workspace_root(&trashed_ws, &owner)
        .await
        .expect("root A");
    for i in 0..5_u8 {
        let (fid, _) = upload_dav(
            &scoped_a,
            &root_a.id,
            &owner,
            &format!("f{i}.txt"),
            0x90 + i,
            256,
        )
        .await;
        scoped_a
            .delete_dav_node(&fid, &owner, &FREE)
            .await
            .expect("trash A file");
        test.system()
            .execute_unchecked(&format!(
                "UPDATE dav_nodes SET deleted_at = to_timestamp({older}::double precision / 1000.0) \
                 WHERE id = '{fid}'"
            ))
            .await
            .expect("stamp A deleted_at");
    }
    scoped_a
        .trash_workspace(&trashed_ws, &owner)
        .await
        .expect("soft-delete ws in org A");

    let scoped_b = test.for_org(&org_b).expect("org_b");
    scoped_b
        .add_organization_member(&owner, OrgRole::Admin)
        .await
        .expect("join b");
    let root_b = scoped_b
        .ensure_workspace_root(&ws_b, &owner)
        .await
        .expect("root B");
    let (fid_b, bid_b) = upload_dav(&scoped_b, &root_b.id, &owner, "due.txt", 0x99, 512).await;
    scoped_b
        .delete_dav_node(&fid_b, &owner, &FREE)
        .await
        .expect("trash B file");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE dav_nodes SET deleted_at = to_timestamp({newer}::double precision / 1000.0) \
             WHERE id = '{fid_b}'"
        ))
        .await
        .expect("stamp B deleted_at");

    let purged = test
        .system()
        .purge_dav_trash_due(now, 30 * DAY_MS, 5)
        .await
        .expect("purge dav trash due");
    assert_eq!(
        purged.deleted_nodes, 1,
        "Org B's active-workspace expired DAV node is purged without starvation by Org A's trashed workspace"
    );
    assert_eq!(
        purged.zeroed_blob_paths,
        vec![BlobKey::for_id(&bid_b)],
        "Org B's zeroed blob returned"
    );
    test.teardown().await;
}

#[tokio::test]
async fn uploads_trigger_blocks_trashed_dav_collection() {
    let test = common::setup().await;
    let user = common::user(&test, "upload_guard_user").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let folder = test
        .create_dav_collection(&root.id, "incoming", &user, None, &[], &FREE)
        .await
        .expect("mkcol");
    let now = test.now_millis();
    let live_upload = Upload {
        id: new_id(),
        user_id: user.clone(),
        workspace_id: String::new(),
        container_id: folder.id.clone(),
        name: "a.txt".to_owned(),
        size: 100,
        content_type: "text/plain".to_owned(),
        created_at: now,
        expires_at: now + 60_000,
        closed_at: None,
        multipart_id: String::new(),
        path: String::new(),
        purpose: UploadPurpose::Dav,
        offset: 0,
        sha256_state: None,
        blob_id: None,
        reservation_id: None,
        part_etags: Vec::new(),
        staged_tail_bytes: 0,
        patching: false,
        patching_since: None,
        patch_lease: None,
        tail_lease: None,
        tail_sha256: None,
        completed_file_id: String::new(),
        client_mtime: None,
    };
    test.create_tus_upload(&live_upload, Some(10_000_000))
        .await
        .expect("upload against live DAV collection succeeds");
    test.delete_dav_node(&folder.id, &user, &FREE)
        .await
        .expect("soft-delete collection");

    // Existing in-flight upload can still be closed/updated after its parent is trashed.
    let closed_rows = test
        .system()
        .execute_unchecked(&format!(
            "UPDATE uploads SET closed_at = to_timestamp({now}::double precision / 1000.0) \
             WHERE id = '{}'",
            live_upload.id
        ))
        .await
        .expect("updating closed_at on existing upload succeeds");
    assert_eq!(closed_rows, 1, "existing upload updated cleanly");

    // Opening a NEW upload against the soft-deleted DAV collection is rejected by DB trigger.
    let mut late_upload = live_upload.clone();
    late_upload.id = new_id();
    let err = test
        .create_tus_upload(&late_upload, Some(10_000_000))
        .await
        .expect_err("new upload against soft-deleted DAV collection must be rejected");
    assert!(
        err.to_string().contains("WebDAV collection")
            || matches!(err, fvoci_store::StoreError::Database(_)),
        "trigger rejected trashed DAV collection: {err}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn waitlist_retention_ttl_purges_expired_and_logs_zero_pii() {
    let test = common::setup().await;
    let now = test.now_millis();
    let old_ts = now - 200 * DAY_MS;
    let fresh_ts = now - 10 * DAY_MS;
    test.system()
        .join_waitlist("old1@example.test", "old", "en", old_ts)
        .await
        .expect("insert old1");
    test.system()
        .join_waitlist("old2@example.test", "old", "ko", old_ts + 1000)
        .await
        .expect("insert old2");
    test.system()
        .join_waitlist("fresh@example.test", "fresh", "en", fresh_ts)
        .await
        .expect("insert fresh");

    let purged = test
        .system()
        .purge_waitlist_due(now, 180 * DAY_MS, 500)
        .await
        .expect("purge waitlist due");
    assert_eq!(purged, 2, "two expired waitlist entries purged");
    let remaining = test
        .system()
        .list_waitlist(RegisterQuery::default())
        .await
        .expect("list remaining");
    assert_eq!(remaining.total, 1, "fresh waitlist entry preserved");
    assert_eq!(
        remaining.entries[0].email, "fresh@example.test",
        "only fresh waitlist email remains"
    );
    let destructions = test
        .system()
        .list_privacy_destructions(RegisterQuery::default())
        .await
        .expect("destructions");
    let row = destructions
        .entries
        .iter()
        .find(|e| {
            e.kind == PrivacyDestructionKind::WaitlistErased
                && e.actor_channel == PrivacyDestructionChannel::Housekeeping
        })
        .expect("housekeeping waitlist destruction recorded");
    assert!(
        !row.subject_ref.contains("old1@example.test")
            && !row
                .destroyed_items
                .to_string()
                .contains("old1@example.test"),
        "0% PII in privacy_destruction_log: {row:?}"
    );
    assert_eq!(
        row.destroyed_items["waitlistEntries"], 2,
        "destruction log records purged count"
    );
    test.teardown().await;
}

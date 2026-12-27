//! Store integration tests for Wave 27A:
//! - Soft-delete WebDAV Trash (quota-counted until purged, parent/name restore validation,
//!   manual purge, workspace empty-trash merging DAV + container blob deltas, and
//!   entitlement-driven automatic retention purge)
//! - An organization's purge once its deletion was asked (`purge_organization`)
//! - Signup Valve state + waitlist persistence/erasure + native feedback submissions.

use std::num::NonZeroU32;

use fvoci_model::feedback::{FeedbackCategory, ValidatedFeedback};
use fvoci_model::signup_valve::SignupValve;
use fvoci_model::{
    BlobKey, BlockType, Container, ContainerKind, ContainerKinds, EntitlementGrantRequest,
    EntitlementMode, EntitlementOverrides, OperatorAuditChannel, OperatorAuditOutcome, OrgRole,
    PrivacyDestructionChannel, PrivacyDestructionEntry, PrivacyDestructionKind, Tier, Upload,
    UploadPurpose, Workspace, new_id,
};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget, PutEmptyDav};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    NewOperatorAudit, OrgDeletionAsked, OrgPurger, Paging, PlanGrant, PlanGrantOutcome,
    RegisterQuery, Store, Tenant, subject_ref_hash,
};
use serde_json::json;

use crate::calls::run;
use crate::common::{self, TestStore};
use crate::dav::{Drive, FREE, Over};
use crate::rows::new_block;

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

impl Drive {
    /// Restores the node from the personal Trash.
    async fn restore(&self, node_id: &str) -> DavRestoreOutcome {
        let target = DavTrashTarget::Personal(&self.user);
        let restored = self.store.restore_deleted_dav_node(target, node_id).await;
        restored.expect("answered")
    }

    /// The names at the top of the personal Trash, sorted.
    async fn trashed(&self) -> Vec<String> {
        let target = DavTrashTarget::Personal(&self.user);
        let page = Paging {
            page: 0,
            per_page: const { NonZeroU32::new(50).unwrap() },
        };
        let trashed = self.store.list_deleted_dav_nodes(target, Some(page));
        let trashed = trashed.await;
        let trashed = trashed.expect("the Trash").into_iter();
        let mut names: Vec<String> = trashed.map(|item| item.name).collect();
        names.sort();
        names
    }

    async fn is_live(&self, node_id: &str) -> bool {
        let node = self.store.get_dav_node(node_id).await;
        node.expect("read").is_some()
    }
}

#[tokio::test]
async fn dav_soft_delete_retains_quota_validates_restore_and_purges_zeroed_blobs() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_trash_user").await;
    let drive = Drive::personal(&test, &user).await;
    let papers = drive.folder("papers").await;
    let (file, blob) = papers.upload("notes.txt", 0x33, 2048).await;
    drive.trash(&file).await;
    drive.holds(&blob, Some(1), 2048, "the soft-delete").await;
    assert!(!drive.is_live(&file).await, "a trashed node is hidden");

    drive.trash(&papers.at).await;
    let parent_in_trash = DavRestoreOutcome::ParentInTrash;
    assert_eq!(drive.restore(&file).await, parent_in_trash);
    let restored = drive.restore(&papers.at).await;
    assert!(matches!(restored, DavRestoreOutcome::Restored(_)));
    let (sibling, _) = papers.upload("notes.txt", 0x44, 512).await;
    let conflict = drive.restore(&file).await;
    assert_eq!(conflict, DavRestoreOutcome::NameConflict, "a live sibling");

    let zeroed = drive.purge(&file).await;
    assert_eq!(zeroed, [BlobKey::for_id(&blob)], "the object to delete");
    drive.holds(&blob, None, 512, "the purge").await;
    assert!(drive.is_live(&sibling).await, "it stays intact");
}

/// `Overwrite: T` deletes the destination as `DELETE` does (RFC 4918 §9.8.4, §9.9.3):
/// into the Trash, with what was trashed under it before, keeping their references and
/// bytes until a purge. A sync client that replaces a folder by `MOVE` loses nothing the
/// user can still restore.
#[tokio::test]
async fn dav_overwrite_by_move_or_copy_sends_the_destination_to_the_trash() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_overwrite_user").await;
    let drive = Drive::personal(&test, &user).await;
    let docs = drive.folder("Docs").await;
    let (report, report_blob) = docs.upload("report.pdf", 0x61, 1000).await;
    let (_, kept_blob) = docs.upload("kept.txt", 0x62, 300).await;
    drive.trash(&report).await;
    let tmp = drive.folder("Docs.tmp").await;
    let (_, new_blob) = tmp.upload("new.txt", 0x63, 200).await;

    drive.move_over(&tmp.at, "Docs").await;
    let trashed = drive.trashed().await;
    assert_eq!(
        trashed,
        ["Docs", "report.pdf"],
        "with what was in its trash"
    );
    for blob in [&report_blob, &kept_blob, &new_blob] {
        drive.holds(blob, Some(1), 1500, "the move").await;
    }

    let other = drive.folder("Other").await;
    let (_, other_blob) = other.upload("x.txt", 0x64, 100).await;
    drive.copy(&tmp.at, "Other", Over::Something).await;
    assert_eq!(drive.trashed().await, ["Docs", "Other", "report.pdf"]);
    // The copy adds its bytes; what it replaced keeps its own in the Trash.
    drive.holds(&other_blob, Some(1), 1800, "the copy").await;
    drive.holds(&new_blob, Some(2), 1800, "the copy").await;
}

/// A node comes back from the Trash with the modification time clients read and the
/// etag it had: neither the delete nor the restore changed its content.
#[tokio::test]
async fn dav_restore_keeps_the_modification_time_and_the_etag() {
    let test = common::setup().await;
    let user = common::user(&test, "dav_restore_mtime_user").await;
    let drive = Drive::personal(&test, &user).await;
    let solo = test.put_dav_empty_resource(PutEmptyDav {
        parent_id: &drive.at,
        name: "solo.txt",
        content_type: "text/plain",
        actor_id: &user,
        mtime: Some(1_700_000_000_000),
        reservation: None,
        complete_upload: None,
        guard: FREE,
    });
    let solo = solo.await.expect("put solo.txt").node;
    drive.trash(&solo.id).await;
    let DavRestoreOutcome::Restored(back) = drive.restore(&solo.id).await else {
        panic!("solo.txt restores");
    };
    let kept = (back.updated_at, back.etag);
    assert_eq!(kept, (1_700_000_000_000, solo.etag));
}

async fn grant_tier(test: &TestStore, op: &str, org_id: &str, tier: Tier, now: i64) {
    let grant = EntitlementGrantRequest {
        tier: Some(tier),
        overrides: EntitlementOverrides::default(),
        reason: format!("set {tier}"),
        ..EntitlementGrantRequest::default()
    };
    let audit = NewOperatorAudit {
        target_org_id: Some(org_id),
        ..sample_audit(op, "grant_org_entitlements", now)
    };
    let grant = PlanGrant {
        grant: &grant.checked().expect("valid grant"),
        granted_by: Some(op),
        audit: &audit,
    };
    let org = test.for_org(org_id).expect("org");
    let granted = org.grant_plan(&grant).await.expect("asked");
    assert!(matches!(granted, PlanGrantOutcome::Granted(_)), "{tier}");
}

/// A new organization with this administrator: its store, itself and its workspace.
async fn organization_of(test: &TestStore, name: &str, admin: &str) -> (Store, [String; 2]) {
    let unset = test.scoped(Tenant::Unset);
    let (org_id, workspace_id) = common::organization(&unset, name).await;
    let org = test.for_org(&org_id).expect("org");
    let joined = org.add_organization_member(admin, OrgRole::Admin).await;
    joined.expect("the administrator joins");
    (org, [org_id, workspace_id])
}

/// Uploads a file that went to the Trash at that time: the file and its blob.
async fn trashed_at(
    test: &TestStore,
    drive: &Drive,
    (name, content): (&str, u8),
    at: i64,
) -> (String, String) {
    let (file, blob) = drive.upload(name, content, 512).await;
    drive.trash(&file).await;
    let at = time_sql(at);
    let stamped = format!("UPDATE dav_nodes SET deleted_at = {at} WHERE id = '{file}'");
    let stamped = run(&test.system(), stamped).await;
    assert_eq!(stamped, 1, "the file in the Trash");
    (file, blob)
}

#[tokio::test]
async fn dav_auto_purge_respects_entitlement_trash_retention_days() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let owner = common::user(&test, "ret_owner").await;
    let now = 2_000_000_000_000_i64;
    let t0 = now - 10 * DAY_MS;
    let mut trashed = Vec::new();
    for (name, tier, content) in [
        ("FreeOrg", Tier::Free, 0x61),
        ("EnterpriseOrg", Tier::Enterprise, 0x62),
    ] {
        let (org, [org_id, _]) = organization_of(&test, name, &owner).await;
        grant_tier(&test, &owner, &org_id, tier, t0).await;
        let drive = Drive::personal(&org, &owner).await;
        let (_, blob) = trashed_at(&test, &drive, ("old.bin", content), t0).await;
        trashed.push((drive, blob));
    }
    let [(free, free_blob), (enterprise, _)] = &trashed[..] else {
        panic!("two organizations");
    };
    let system = test.system();
    let purged = system.purge_dav_trash_due(now, 30 * DAY_MS, 200).await;
    let purged = purged.expect("purged");
    assert_eq!(purged.deleted_nodes, 1, "only of the FREE org");
    assert_eq!(purged.zeroed_blob_paths, [BlobKey::for_id(free_blob)]);
    assert_eq!(free.trashed().await, [""; 0], "its expired trash is gone");
    let kept = enterprise.trashed().await;
    assert_eq!(kept, ["old.bin"], "ENTERPRISE keeps it indefinitely");
}

/// Removes the organization of `scoped` for good, as its administrator `admin` asks to
/// delete it by its `name` and the housekeeping purges it once its wait ends at `now`:
/// the objects to delete.
async fn purged(scoped: &Store, admin: &str, name: &str, now: i64) -> Vec<String> {
    let asked = scoped.ask_org_deletion(admin, name, now, now).await;
    let asked = asked.expect("asked");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)), "{asked:?}");
    let purger = OrgPurger::Housekeeping;
    let removed = scoped.purge_organization(purger, now).await;
    let removed = removed.expect("purged").expect("it is removed");
    removed.purged.zeroed_blob_paths
}

/// Stores a board of the workspace.
async fn board(store: &Store, workspace_id: &str, user_id: &str) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        kind: ContainerKind::Board,
        title: "Old board".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container(&mut board, user_id).await;
    stored.expect("a board");
    board.id
}

/// The register of what was destroyed.
async fn destructions(test: &TestStore) -> Vec<PrivacyDestructionEntry> {
    let system = test.system();
    let page = system.list_privacy_destructions(RegisterQuery::default());
    page.await.expect("the register").entries
}

#[tokio::test]
async fn org_purge_and_empty_workspace_trash_free_blobs() {
    let test = common::setup().await;
    let admin = common::user(&test, "org_purge_admin").await;
    let (org, [_, ws_id]) = organization_of(&test, "EphemeralLab", &admin).await;
    let drive = Drive::shared(&org, &ws_id, &admin).await;
    let (draft, draft_blob) = drive.upload("draft.pdf", 0x71, 4096).await;
    let (live, live_blob) = drive.upload("live.pdf", 0x72, 2048).await;
    let board = board(&org, &ws_id, &admin).await;
    let trashed = org.delete_container(&board, &admin).await;
    trashed.expect("trash board");
    drive.trash(&draft).await;

    let target = DavTrashTarget::Workspace {
        workspace_id: &ws_id,
        also_personal_of: None,
    };
    let emptied = org.empty_workspace_trash(&ws_id, None, ContainerKinds::EVERY, Some(target));
    let emptied = emptied.await.expect("empty trash");
    let purged_counts = (emptied.purged_containers, emptied.purged_files);
    assert_eq!(purged_counts, (1, 1), "one board, one DAV file");
    let zeroed = emptied.zeroed_blob_paths;
    assert_eq!(zeroed, [BlobKey::for_id(&draft_blob)]);
    drive.holds(&live_blob, Some(1), 2048, "emptying").await;
    assert!(drive.is_live(&live).await, "live.pdf is untouched");

    let zeroed = purged(&org, &admin, "EphemeralLab", test.now_millis()).await;
    assert_eq!(zeroed, [BlobKey::for_id(&live_blob)], "the live blob");
    let destroyed = destructions(&test).await;
    let mut destroyed = destroyed.iter().map(|entry| entry.kind);
    let is_recorded = destroyed.any(|kind| kind == PrivacyDestructionKind::OrgPurgedGrace);
    assert!(is_recorded, "in the 0%-PII privacy_destruction_log");
}

#[tokio::test]
async fn signup_valve_waitlist_and_feedback_lifecycle() {
    let test = common::setup().await;
    let user = common::user(&test, "feedback_user").await;
    let system = test.system();
    let now = test.now_millis();

    let valve = system.signup_valve().await.expect("default valve").valve;
    assert_eq!(valve, SignupValve::Open, "default signup valve is open");
    let audit = sample_audit(&user, "update_signup_valve", now);
    let set = system.set_signup_valve(SignupValve::Waitlist, now, &audit);
    let set = set.await.expect("set waitlist");
    let expected = (SignupValve::Waitlist, Some(now));
    assert_eq!((set.valve, set.updated_at), expected);

    for (email, at, is_new) in [
        ("Waiter@Example.Edu", now, true),
        ("waiter@example.edu", now + 1000, false),
    ] {
        let joined = system.join_waitlist(email, "Research lab", "ko", at).await;
        assert_eq!(joined.expect("asked"), is_new, "of either case");
    }
    let waiting = system.list_waitlist(RegisterQuery::default()).await;
    let waiting = waiting.expect("list waitlist");
    assert_eq!(waiting.total, 1, "one waitlist row stored");
    let entry = &waiting.entries[0].id;
    let audit = sample_audit(&user, "erase_waitlist_entry", now + 2000);
    let erased = system.erase_waitlist_entry(entry, &user, now + 2000, &audit);
    assert!(erased.await.expect("asked"), "waitlist entry erased");
    let destroyed = destructions(&test).await.into_iter();
    let mut destroyed = destroyed.filter(|e| e.kind == PrivacyDestructionKind::WaitlistErased);
    let erasure = destroyed.next().expect("the erasure is logged");
    // Nothing derived from the address: a digest of it is found again by hashing a guess.
    let by_row = subject_ref_hash("waitlist", entry);
    assert_eq!(erasure.subject_ref, by_row, "of the row's identifier");
    for address in ["waiter@example.edu", "Waiter@Example.Edu"] {
        let guess = subject_ref_hash("waitlist", address);
        assert_ne!(erasure.subject_ref, guess, "no digest of the address");
    }

    let feedback = ValidatedFeedback {
        category: FeedbackCategory::Bug,
        summary: "Trash dialog shortcut".to_owned(),
        message: "Escape closes cleanly.".to_owned(),
        contact_email: "reply@example.edu".to_owned(),
    };
    let submitted = system.create_feedback_submission(&user, &feedback, now + 3000);
    let submitted = submitted.await.expect("create feedback").id;
    let listed = system.list_feedback_submissions(RegisterQuery::default());
    let listed = listed.await.expect("list feedback").entries;
    let listed: Vec<&str> = listed.iter().map(|one| &*one.id).collect();
    assert_eq!(listed, [&submitted]);
    let audit = sample_audit(&user, "delete_feedback", now + 4000);
    let deleted = system.delete_feedback_submission(&submitted, &audit).await;
    assert!(deleted.expect("asked"), "operator feedback delete succeeds");
}

/// Creates a further workspace of the organization.
async fn workspace(store: &Store, title: &str, creator: &str) -> String {
    let workspace = Workspace {
        id: new_id(),
        title: title.to_owned(),
        ..Workspace::default()
    };
    let created = store.create_named_workspace(&workspace, creator).await;
    created.expect("create workspace");
    workspace.id
}

#[tokio::test]
async fn multi_workspace_org_purge_holds_lock_rank_and_frees_all_blobs() {
    let test = common::setup().await;
    let admin = common::user(&test, "multi_ws_org_admin").await;
    let (org, [_, first]) = organization_of(&test, "MultiWsLab", &admin).await;
    let second = workspace(&org, "Second Workspace", &admin).await;
    // Seed boards + blocks + WebDAV files across BOTH workspaces + personal drive,
    // including a deduplicated blob shared across workspaces.
    let personal = Drive::personal(&org, &admin).await;
    let mut blobs = vec![personal.upload("mine.bin", 0x84, 256).await.1];
    for (ws, content, name) in [(&first, 0x81, "a.bin"), (&second, 0x82, "b.bin")] {
        let board = board(&org, ws, &admin).await;
        let mut card = [new_block(&board, "", BlockType::Card)];
        common::insert_blocks(&org, &mut card, &admin).await;
        let drive = Drive::shared(&org, ws, &admin).await;
        blobs.push(drive.upload(name, content, 1024).await.1);
        blobs.push(drive.upload("shared.bin", 0x83, 512).await.1);
    }
    let mut expected: Vec<String> = blobs.iter().map(|id| BlobKey::for_id(id)).collect();
    expected.sort_unstable();
    expected.dedup();
    assert_eq!(expected.len(), 4, "one is shared");
    let zeroed = purged(&org, &admin, "MultiWsLab", test.now_millis()).await;
    assert_eq!(
        zeroed, expected,
        "of both workspaces and the personal drive"
    );
}

#[tokio::test]
async fn dav_auto_purge_skips_soft_deleted_workspaces_without_starving_active_orgs() {
    let test = common::setup().await;
    let owner = common::user(&test, "starve_owner").await;
    let now = 2_000_000_000_000_i64;
    let (older, newer) = (now - 60 * DAY_MS, now - 40 * DAY_MS);

    let (starving, _) = organization_of(&test, "StarveOrgA", &owner).await;
    let trashed_ws = workspace(&starving, "TrashedWs", &owner).await;
    let drive = Drive::shared(&starving, &trashed_ws, &owner).await;
    for (name, content) in [
        ("f0.txt", 0x90),
        ("f1.txt", 0x91),
        ("f2.txt", 0x92),
        ("f3.txt", 0x93),
        ("f4.txt", 0x94),
    ] {
        trashed_at(&test, &drive, (name, content), older).await;
    }
    let trashed = starving.trash_workspace(&trashed_ws, &owner).await;
    trashed.expect("soft-delete ws in org A");
    let (active, [_, ws]) = organization_of(&test, "StarveOrgB", &owner).await;
    let drive = Drive::shared(&active, &ws, &owner).await;
    let (_, blob) = trashed_at(&test, &drive, ("due.txt", 0x99), newer).await;

    let system = test.system();
    let purged = system.purge_dav_trash_due(now, 30 * DAY_MS, 5).await;
    let purged = purged.expect("purged");
    assert_eq!(
        purged.deleted_nodes, 1,
        "Org A's five do not starve Org B's"
    );
    assert_eq!(purged.zeroed_blob_paths, [BlobKey::for_id(&blob)]);
}

#[tokio::test]
async fn uploads_trigger_blocks_trashed_dav_collection() {
    let test = common::setup().await;
    let user = common::user(&test, "upload_guard_user").await;
    let drive = Drive::personal(&test, &user).await;
    let folder = drive.folder("incoming").await;
    let now = test.now_millis();
    let live = Upload {
        id: new_id(),
        user_id: user.clone(),
        workspace_id: String::new(),
        container_id: folder.at.clone(),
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
    let opened = test.create_tus_upload(&live, Some(10_000_000)).await;
    opened.expect("upload against live DAV collection succeeds");
    drive.trash(&folder.at).await;
    // Existing in-flight upload can still be closed/updated after its parent is trashed.
    let (id, at) = (&live.id, time_sql(now));
    let closed = format!("UPDATE uploads SET closed_at = {at} WHERE id = '{id}'");
    assert_eq!(run(&test.system(), closed).await, 1);
    // Opening a NEW upload against the soft-deleted DAV collection is rejected by DB trigger.
    let late = Upload {
        id: new_id(),
        ..live
    };
    let refused = test.create_tus_upload(&late, Some(10_000_000)).await;
    let refused = refused.expect_err("it is in the Trash");
    let is_by_trigger = refused.to_string().contains("WebDAV collection");
    assert!(is_by_trigger, "the trigger rejects it: {refused}");
}

#[tokio::test]
async fn waitlist_retention_ttl_purges_expired_and_logs_zero_pii() {
    let test = common::setup().await;
    let system = test.system();
    let now = test.now_millis();
    let old = now - 200 * DAY_MS;
    for (email, role, language, at) in [
        ("old1@example.test", "old", "en", old),
        ("old2@example.test", "old", "ko", old + 1000),
        ("fresh@example.test", "fresh", "en", now - 10 * DAY_MS),
    ] {
        let joined = system.join_waitlist(email, role, language, at).await;
        joined.expect("on the waitlist");
    }
    let purged = system.purge_waitlist_due(now, 180 * DAY_MS, 500).await;
    assert_eq!(purged.expect("purged"), 2, "two expired entries");
    let remaining = system.list_waitlist(RegisterQuery::default()).await;
    let remaining = remaining.expect("list remaining");
    assert_eq!(remaining.total, 1, "fresh waitlist entry preserved");
    assert_eq!(remaining.entries[0].email, "fresh@example.test");
    let destroyed = destructions(&test).await.into_iter();
    let mut destroyed = destroyed.filter(|entry| {
        entry.kind == PrivacyDestructionKind::WaitlistErased
            && entry.actor_channel == PrivacyDestructionChannel::Housekeeping
    });
    let row = destroyed.next().expect("housekeeping's is recorded");
    let items = row.destroyed_items.to_string();
    for address in ["old1@example.test", "old2@example.test"] {
        let is_told = row.subject_ref.contains(address) || items.contains(address);
        assert!(!is_told, "0% PII in privacy_destruction_log: {row:?}");
    }
    assert_eq!(row.destroyed_items["waitlistEntries"], 2, "the count");
}

//! Korean PIPA statutory register immutability, automatic legal logging, PII-free
//! destruction ledger, and personal-space exclusion invariants.

use std::time::{SystemTime, UNIX_EPOCH};

use fvoci_model::{
    AdminPrivilegeChannel, BlockPatch, BlockType, CardPropertyDefinition, Container, ContainerRole,
    ContainerVisibility, CourseLimits, InstanceRole, JsonMap, NewCourseMeeting, NewUnit,
    NewUnitReview, OperatorAuditChannel, OperatorAuditOutcome, OrgKind, OrgRole,
    PrivacyDestructionChannel, PrivacyDestructionKind, PropertyChanges, PropertyType, UnitKind,
    new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    AgeConfirmation, AuditListScope, Erasing, ErasureAudit, ErasureEnd, ErasureInitiator, Making,
    NewOperatorAudit, ReconsentInput, RegisterQuery, Signup, SignupStart, StoreError,
    SuspensionAction, SuspensionOutcome,
};
use serde_json::json;

use crate::account_erasure::erase_from_organizations;
use crate::calls::run;
use crate::common::{self, TestStore};
use crate::course_exams::create_course;
use crate::rows::{member, save_members, users};

const DAY_MS: i64 = 86_400_000;

fn wall_now_ms() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let since = since.expect("system clock after epoch").as_millis();
    i64::try_from(since).expect("epoch millis fits i64")
}

/// Asserts that the database refuses the statement.
async fn refused(test: &TestStore, statement: &str) {
    let answer = test.execute_unchecked(statement).await;
    assert!(answer.is_err(), "must be blocked: {statement}");
}

/// An entry of the operators' audit log that `actor` makes on the web.
fn entry(actor: &str, created_at: i64) -> NewOperatorAudit<'_> {
    NewOperatorAudit {
        actor_user_id: Some(actor),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "127.0.0.1",
        user_agent: "test-agent",
        action: "users_search",
        subject_user_id: None,
        target_org_id: None,
        reason: "PIPA Art 35 lookup",
        outcome: OperatorAuditOutcome::Succeeded,
        detail: json!({}).into(),
        created_at,
    }
}

async fn recorded(test: &TestStore, entry: &NewOperatorAudit<'_>) -> String {
    let recorded = test.record_operator_audit(entry).await;
    recorded.expect("audit recorded")
}

/// Signs the log off up to the entry; how many entries that inspected.
async fn inspect(test: &TestStore, inspector: &str, up_to: &str, now: i64) -> i64 {
    let inspection = NewOperatorAudit {
        action: "inspect_audit_log",
        reason: "Monthly PIPA safety inspection",
        detail: json!({"upToId": up_to}).into(),
        ..entry(inspector, now)
    };
    let inspected = test.inspect_operator_audit(inspector, up_to, now, &inspection);
    let inspected = inspected.await.expect("the inspection succeeds");
    i64::try_from(inspected.inspected_count).expect("a count")
}

/// Statutory triggers on `operator_audit_log` prevent arbitrary updates and deletions
/// under 731 days (2 years including leap day) while allowing one-time inspection
/// sign-off and post-retention pruning.
#[tokio::test]
async fn operator_audit_log_enforces_immutability_and_one_time_inspection() {
    let test = common::setup().await;
    let admin = common::user(&test, "auditor").await;
    let now = wall_now_ms();
    let aged = async |days: i64| {
        let entry = NewOperatorAudit {
            actor_channel: OperatorAuditChannel::UnixSocket,
            ..entry(&admin, now - days * DAY_MS)
        };
        recorded(&test, &entry).await
    };
    let change =
        |id: &str, set: &str| format!("UPDATE operator_audit_log SET {set} WHERE id = '{id}'");
    let delete = |id: &str| format!("DELETE FROM operator_audit_log WHERE id = '{id}'");

    let recent = recorded(&test, &entry(&admin, now)).await;
    refused(&test, &change(&recent, "reason = 'tampered'")).await;
    refused(&test, &delete(&recent)).await;
    // Leap-year boundary: 730 days old is still under 731 days and MUST be blocked.
    refused(&test, &delete(&aged(730).await)).await;

    assert_eq!(inspect(&test, &admin, &recent, now + 1000).await, 2);
    let again = format!("inspected_at = {}", time_sql(now + 2000));
    refused(&test, &change(&recent, &again)).await;
    let expired = aged(732).await;
    assert_eq!(run(&test, delete(&expired)).await, 1, "over 731 days");
}

/// The statement that puts a row in `admin_privilege_log`: `actor` made themselves an
/// administrator through the channel.
fn privilege(id: &str, actor: &str, channel: &str, created_at: i64) -> String {
    let at = time_sql(created_at);
    format!(
        "INSERT INTO admin_privilege_log (id, actor_user_id, actor_channel, target_user_id, \
         granted, reason, client_ip, created_at) VALUES ('{id}', '{actor}', '{channel}', \
         '{actor}', true, 'grant test', '127.0.0.1', {at})"
    )
}

/// The statement that puts a row in `privacy_destruction_log`: what of whom was destroyed,
/// as its kind, the channel and the reason, by the actor (an SQL value).
fn destruction(id: &str, [kind, channel, reason]: [&str; 3], actor: &str, at: i64) -> String {
    let at = time_sql(at);
    format!(
        "INSERT INTO privacy_destruction_log (id, subject_ref, kind, actor_channel, \
         actor_user_id, reason, destroyed_items, created_at) VALUES ('{id}', 'sha256:abc', \
         '{kind}', '{channel}', {actor}, '{reason}', '{{\"profile\":true}}', {at})"
    )
}

/// What `privacy_destruction_log` takes, as its kind, the channel and the reason.
const GRACE: [&str; 3] = [
    "account_erased_grace",
    "housekeeping",
    "grace_period_expired",
];
const BY_OPERATOR: [&str; 3] = ["account_erased_operator", "web_admin", "operator_erasure"];
const SIGNUP: [&str; 3] = [
    "expired_signup_purged",
    "housekeeping",
    "expired_signup_purged",
];

/// Statutory triggers on `admin_privilege_log` and `privacy_destruction_log` block all
/// updates and deletions under 1,096 days (3 years including leap day) while allowing
/// post-retention pruning.
#[tokio::test]
async fn privilege_and_destruction_logs_enforce_three_year_immutability() {
    let test = common::setup().await;
    let admin = common::user(&test, "auditor2").await;
    let now = wall_now_ms();
    let (kept, pruned) = (now - 1095 * DAY_MS, now - 1097 * DAY_MS);
    for (table, insert) in [
        (
            "admin_privilege_log",
            [
                privilege("ID", &admin, "web_admin", kept),
                privilege("ID", &admin, "bootstrap", pruned),
            ],
        ),
        (
            "privacy_destruction_log",
            [
                destruction("ID", GRACE, "NULL", kept),
                destruction("ID", SIGNUP, "NULL", pruned),
            ],
        ),
    ] {
        let ids = [new_id(), new_id()];
        for (insert, id) in insert.iter().zip(&ids) {
            assert_eq!(run(&test, insert.replace("ID", id)).await, 1);
        }
        let [recent, old] = ids;
        let delete = |id: &str| format!("DELETE FROM {table} WHERE id = '{id}'");
        let edit = format!("UPDATE {table} SET reason = 'edited' WHERE id = '{recent}'");
        refused(&test, &edit).await;
        refused(&test, &delete(&recent)).await;
        assert_eq!(run(&test, delete(&old)).await, 1, "{table}: over 1096 days");
    }
}

async fn consent(test: &TestStore, user_id: &str, now: i64) {
    let consent = ReconsentInput {
        terms_version: Some("2026-01"),
        privacy_version: Some("2026-01"),
        age_confirmation: AgeConfirmation::Confirmed,
        now,
    };
    let consented = test.record_reconsent(user_id, consent).await;
    consented.expect("consent recorded");
}

/// The founder, and somebody they made an administrator of the instance, who consented.
async fn founder_and_target(test: &TestStore, now: i64) -> [String; 2] {
    let [founder, target] = users(test, ["founder_admin", "target_secret_person"]).await;
    let is_admin = format!("UPDATE users SET is_admin = true WHERE id = '{founder}'");
    run(test, is_admin).await;
    let role = OrgRole::Admin.as_str();
    let in_org =
        format!("UPDATE organization_members SET role = '{role}' WHERE user_id = '{founder}'");
    run(test, in_org).await;
    let (made, reason) = (InstanceRole::Administrator, "promoted for PIPA audit");
    let promoted = test.set_user_admin_with_audit(&target, made, &founder, reason, "10.0.0.5");
    promoted.await.expect("the target is promoted");
    consent(test, &target, now).await;
    [founder, target]
}

/// Erases the account, as an operator does on the web.
async fn erase_by_operator(test: &TestStore, actor_id: &str, target_id: &str, now: i64) {
    let system = test.system();
    let begun = system.begin_account_erasure(target_id, now, Erasing::AtOnce);
    begun.await.expect("erasure started");
    erase_from_organizations(test, target_id, Erasing::AtOnce).await;
    let audit = ErasureAudit {
        kind: PrivacyDestructionKind::AccountErasedOperator,
        actor_channel: PrivacyDestructionChannel::WebAdmin,
        actor_user_id: Some(actor_id),
        personal_space_destroyed: false,
    };
    let ended = system.finish_account_erasure_with_audit(target_id, now + 10, audit, None);
    let ended = ended.await.expect("erasure finished");
    assert_eq!(ended, ErasureEnd::Erased, "erasure should finish cleanly");
}

/// Admin privilege changes, expired signup purges, and account erasures automatically
/// write immutable legal registers with zero raw PII in `privacy_destruction_log`.
#[tokio::test]
async fn privilege_and_destruction_registers_log_automatically_without_pii() {
    let test = common::setup().await;
    let now = 1_800_000_000_000;
    let [founder, target] = founder_and_target(&test, now).await;
    let asked = now - 8 * DAY_MS;
    let mut expired = Signup {
        id: new_id(),
        username: "secret_signup_user".to_owned(),
        email: "secret.signup@example.test".to_owned(),
        custom_name: String::new(),
        password_hash: "hash".to_owned(),
        language: "ko".to_owned(),
        start: SignupStart::Organization("SecretOrg".to_owned()),
        browser_hash: String::new(),
        terms_version: Some("2026-01".to_owned()),
        privacy_version: Some("2026-01".to_owned()),
        age_confirmed: true,
        consented_at: Some(asked),
        created_at: asked,
        expires_at: now - DAY_MS,
    };
    let stored = test.create_signup(&mut expired, None, asked, None, None);
    stored.await.expect("expired signup stored");
    assert_eq!(test.remove_ended_signups(now).await.expect("purged"), 1);
    erase_by_operator(&test, &founder, &target, now).await;

    let privileges = test.list_admin_privileges(RegisterQuery::default()).await;
    let privileges = privileges.expect("privilege log listed").entries;
    let of_target = privileges.iter().filter(|one| one.target_user_id == target);
    let mut of_target: Vec<_> = of_target
        .map(|one| (one.granted, one.actor_channel, one.client_ip.as_str()))
        .collect();
    of_target.sort_by_key(|(granted, _, _)| !granted);
    let [granted, revoked] = of_target[..] else {
        panic!("a grant and its end: {privileges:?}");
    };
    assert_eq!(granted, (true, AdminPrivilegeChannel::WebAdmin, "10.0.0.5"));
    let end = (revoked.0, revoked.1);
    assert_eq!(end, (false, AdminPrivilegeChannel::Erasure));

    let destroyed = test.list_privacy_destructions(RegisterQuery::default());
    let destroyed = destroyed.await.expect("destruction log listed");
    assert!(destroyed.entries.len() >= 2, "{:?}", destroyed.entries);
    let serialized = serde_json::to_string(&destroyed).expect("json");
    for pii in [
        "secret_signup_user",
        "secret.signup@example.test",
        "target_secret_person",
        "target_secret_person@example.com",
    ] {
        assert!(!serialized.contains(pii), "{pii:?} leaked: {serialized}");
    }
    let by_operator = PrivacyDestructionKind::AccountErasedOperator;
    let mut entries = destroyed.entries.iter();
    let erasure = entries.find(|entry| entry.kind == by_operator);
    let erasure = erasure.expect("operator erasure entry present");
    assert!(erasure.subject_ref.starts_with("sha256:"), "{erasure:?}");
    assert_eq!(erasure.destroyed_items["consents"], json!(1));

    let audit = test.list_operator_audit(RegisterQuery::default(), AuditListScope::UninspectedOnly);
    assert_eq!(audit.await.expect("audit list").entries, []);
}

/// Operator overview, operator user search, and `PersonalDataPackage` strictly exclude
/// personal spaces (`kind = 'personal'`), diaries, and customer content.
#[tokio::test]
async fn operator_queries_and_package_exclude_personal_spaces() {
    let test = common::setup().await;
    let user_id = common::user(&test, "kim_subject").await;
    let spaces = test.workspaces_of_user(&user_id, Making::with_password());
    let mut spaces = spaces.await.expect("workspaces").into_iter();
    let personal = spaces.find(|space| space.kind == OrgKind::Personal);
    let personal = personal.expect("user has a personal space");
    let (org, workspace) = (&personal.org_id, &personal.id);
    let (org_name, name) = ("PRIVATE_PERSONAL_SPACE", "PRIVATE_DIARY_WS");
    // Through the space's own handle: the shared organization's wall takes none of its rows.
    let space = test.for_org(org).expect("the personal space");
    for statement in [
        format!("UPDATE organizations SET name = '{org_name}' WHERE id = '{org}'"),
        format!("UPDATE workspaces SET name = '{name}' WHERE id = '{workspace}'"),
    ] {
        assert_eq!(run(&space, statement).await, 1, "the space is labelled");
    }
    let overview = test.operator_overview().await.expect("overview");
    assert_eq!(overview.shared_organization_count, 1);

    let mut told = Vec::new();
    for (asked, found) in [("KIM_SUBJECT", 1), (&user_id, 1), ("kim\0", 0)] {
        let search = test.operator_search_users(asked, 20).await;
        let search = search.expect("searched");
        assert_eq!(search.len(), found, "{asked:?}");
        told.push(serde_json::to_string(&search).expect("json"));
    }
    let package = test.personal_data_package(&user_id, 1_850_000_000_000);
    let package = package.await.expect("package");
    told.push(serde_json::to_string(&package).expect("json"));
    for json in told {
        for private in [org, workspace, org_name, name] {
            assert!(!json.contains(private), "{private}: {json}");
        }
    }
    let mut organizations = package.organizations.iter().map(|org| &org.id);
    assert_eq!(organizations.next(), Some(&test.org_id));
    assert_eq!(organizations.next(), None, "the shared one alone");
}

async fn insert_bare_user(test: &TestStore, username: &str, now: i64) -> String {
    let (id, at) = (new_id(), time_sql(now));
    let insert = format!(
        "INSERT INTO users (id, username, email, password_hash, created_at, updated_at) \
         VALUES ('{id}', '{username}', '{username}@example.test', 'hash', {at}, {at})"
    );
    run(test, insert).await;
    id
}

/// `user_consent_log` blocks arbitrary `UPDATE` and active-user `DELETE` via DB triggers
/// while permitting cleanup during account erasure and `ON DELETE CASCADE`; statutory log
/// foreign keys (`ON DELETE RESTRICT`) prevent deleting referenced operator user rows.
#[tokio::test]
async fn user_consent_log_immutability_and_on_delete_restrict() {
    let test = common::setup().await;
    let now = wall_now_ms();
    let [admin, target] = founder_and_target(&test, now).await;
    let of_target = format!("WHERE user_id = '{target}'");
    let tamper = format!("UPDATE user_consent_log SET terms_version = 'tampered' {of_target}");
    refused(&test, &tamper).await;
    refused(&test, &format!("DELETE FROM user_consent_log {of_target}")).await;
    // Account erasure sets erase_started_at before deleting user_consent_log and succeeds.
    erase_by_operator(&test, &admin, &target, now).await;

    // A standalone user with consent rows and no statutory log FK references can be removed
    // via ON DELETE CASCADE without tripping the consent trigger.
    let alone = insert_bare_user(&test, "cascade_consent_user", now).await;
    consent(&test, &alone, now).await;
    let deleted = run(&test, format!("DELETE FROM users WHERE id = '{alone}'")).await;
    assert_eq!(deleted, 1, "its consents go with the user");
}

/// Foreign keys on `admin_privilege_log`, `operator_audit_log`, and `privacy_destruction_log`
/// use `ON DELETE RESTRICT`, preventing deletion of referenced operator user rows.
#[tokio::test]
async fn statutory_logs_enforce_on_delete_restrict() {
    let test = common::setup().await;
    let now = wall_now_ms();
    let promoted = insert_bare_user(&test, "priv_actor_restrict", now).await;
    let audited = insert_bare_user(&test, "audit_actor_restrict", now).await;
    let inspector = insert_bare_user(&test, "inspector_restrict", now).await;
    let destroyer = insert_bare_user(&test, "dest_actor_restrict", now).await;
    run(&test, privilege(&new_id(), &promoted, "web_admin", now)).await;
    let audit_id = recorded(&test, &entry(&audited, now)).await;
    inspect(&test, &inspector, &audit_id, now + 1000).await;
    let actor = format!("'{destroyer}'");
    run(&test, destruction(&new_id(), BY_OPERATOR, &actor, now)).await;

    // `admin_privilege_log.actor_user_id`, `operator_audit_log.actor_user_id` and
    // `.inspected_by`, and `privacy_destruction_log.actor_user_id`.
    for user_id in [&promoted, &audited, &inspector, &destroyer] {
        refused(&test, &format!("DELETE FROM users WHERE id = '{user_id}'")).await;
    }
}

/// Persisted erasure initiator metadata survives a crash between `begin_account_erasure`
/// and `finish_account_erasure`, so default housekeeping recovery still logs the original
/// operator erasure kind, channel, actor, and canonical reason code.
#[tokio::test]
async fn erasure_crash_recovery_preserves_operator_initiator() {
    let test = common::setup().await;
    let now = 1_820_000_000_000;
    let [admin, target] = founder_and_target(&test, now).await;
    let system = test.system();
    let (at_once, initiator) = (Erasing::AtOnce, ErasureInitiator::operator_web(&admin));
    let begun = system.begin_account_erasure_with_initiator(&target, now, at_once, &initiator);
    begun.await.expect("erasure started with initiator");
    let kept = system.erasure_initiator(&target).await;
    assert_eq!(kept.expect("initiator read"), Some(initiator));
    erase_from_organizations(&test, &target, at_once).await;
    // Simulate housekeeping recovery calling finish_account_erasure with default grace audit.
    let ended = system.finish_account_erasure(&target, now + 50).await;
    assert_eq!(ended.expect("recovery finish"), ErasureEnd::Erased);

    let destroyed = test.list_privacy_destructions(RegisterQuery::default());
    let mut destroyed = destroyed.await.expect("destructions").entries.into_iter();
    let by_operator = PrivacyDestructionKind::AccountErasedOperator;
    let entry = destroyed.find(|entry| entry.kind == by_operator);
    let entry = entry.expect("recovered erasure keeps AccountErasedOperator kind");
    assert_eq!(entry.actor_channel, PrivacyDestructionChannel::WebAdmin);
    assert_eq!(entry.actor_user_id, Some(admin));
    assert_eq!(entry.reason, "operator_erasure");
}

/// If the atomic `operator_audit_log` insert fails (e.g., blank reason violating DB CHECK),
/// the surrounding operator mutation rolls back cleanly so no unaudited mutation commits.
#[tokio::test]
async fn atomic_operator_mutation_rolls_back_when_audit_insert_fails() {
    let test = common::setup().await;
    let now = 1_830_000_000_000;
    let [admin, target] = users(&test, ["atomic_admin", "atomic_target"]).await;
    let is_admin = format!("UPDATE users SET is_admin = true WHERE id = '{admin}'");
    run(&test, is_admin).await;
    let broken = NewOperatorAudit {
        action: "suspend_processing",
        subject_user_id: Some(&target),
        reason: "",
        ..entry(&admin, now)
    };
    let reason = "valid suspend reason";
    let suspend = SuspensionAction::Suspend { reason };
    let aborted = test.operator_set_processing_suspended(&target, suspend, now, Some(&broken));
    aborted.await.expect_err("an invalid entry aborts it");
    let suspended = test.is_processing_suspended(&target).await;
    assert!(!suspended.expect("read"), "the suspension is rolled back");

    let aborted = test.update_instance_policies("2099-01", "2099-01", now, Some(&broken));
    aborted.await.expect_err("an invalid entry aborts it");
    let policies = test.instance_policies().await.expect("policies");
    assert_eq!(policies.terms_version, "", "policy update rolled back");
}

/// A card of the learner's that is due on 2026-11-20.
async fn seed_due_card(test: &TestStore, admin: &str, learner: &str) {
    let (assignee, due) = (new_id(), new_id());
    let mut board = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Open,
        title: "Due Board".to_owned(),
        card_properties: vec![
            CardPropertyDefinition::new(assignee.clone(), "Assignee", PropertyType::Person),
            CardPropertyDefinition::new(due.clone(), "Due", PropertyType::Date),
        ],
        due_date_property_id: Some(due.clone()),
        ..Container::default()
    };
    let stored = test.insert_container_with_admin(&mut board, admin).await;
    stored.expect("board");
    let mut card = [crate::rows::new_block(&board.id, "", BlockType::Card)];
    common::insert_blocks(test, &mut card, admin).await;
    let mut updated = JsonMap::new();
    updated.insert(assignee, json!(learner));
    updated.insert(due, json!({"from": "2026-11-20"}));
    let patch = BlockPatch {
        property_changes: PropertyChanges {
            updated,
            deleted: Vec::new(),
        },
        ..BlockPatch::default()
    };
    let patched = test.patch_block(&card[0].id, &patch, admin).await;
    patched.expect("card assigned with due date");
}

/// A review of the learner's that is due on 2026-11-20, and a meeting of their course an
/// hour from now.
async fn seed_course_review_and_meeting(test: &TestStore, admin: &str, learner: &str, now: i64) {
    let course = create_course(test, &test.workspace_id, admin).await;
    save_members(test, &[member(&course, learner, ContainerRole::Viewer)]).await;
    let unit = NewUnit {
        kind: UnitKind::Unit,
        title: "Chapter 1".to_owned(),
        ..NewUnit::default()
    };
    let unit = test.create_unit(&course, &unit, CourseLimits::DEFAULT, admin);
    let unit = unit.await.expect("unit").first.id;
    let review = NewUnitReview {
        scheduled_date: "2026-11-20".to_owned(),
        interval_days: 1,
    };
    let scheduled = test.schedule_unit_review(&course, &unit, learner, &review, None);
    scheduled.await.expect("review");
    let meeting = NewCourseMeeting {
        title: "Upcoming Session".to_owned(),
        starts_at: now + 3_600_000,
        location: String::new(),
        unit_ids: Vec::new(),
        presenter_id: None,
        host_id: None,
        notes: String::new(),
    };
    let meeting = meeting.check_request().expect("valid meeting");
    let stored = test.create_course_meeting(&course, &meeting).await;
    stored.expect("meeting");
}

/// Suspended accounts (`processing_suspended_at IS NOT NULL`) are excluded from due-soon
/// card candidates, due unit-review notification scans, and upcoming course meeting alerts.
#[tokio::test]
async fn suspended_user_excluded_from_background_notification_queries() {
    let test = common::setup().await;
    let now = 1_840_000_000_000;
    let [admin, learner] = users(&test, ["bg_admin", "bg_learner"]).await;
    for user_id in [&admin, &learner] {
        common::works_in(&test, &test.workspace_id, user_id).await;
    }
    let is_admin = format!("UPDATE users SET is_admin = true WHERE id = '{admin}'");
    run(&test, is_admin).await;
    seed_due_card(&test, &admin, &learner).await;
    seed_course_review_and_meeting(&test, &admin, &learner, now).await;
    let system = test.system();
    // Whether the learner is among the candidates of the due cards, and of the due reviews.
    let is_found = async || {
        let cards = system.due_soon_card_candidates(None, "2026-11-24", None, 50);
        let mut cards = cards.await.expect("due cards").into_iter();
        let reviews = system.due_unnotified_reviews("2026-11-24", None, 50);
        let mut reviews = reviews.await.expect("due reviews").into_iter();
        (
            cards.any(|card| card.user_id == learner),
            reviews.any(|review| review.user_id == learner),
        )
    };

    assert_eq!(is_found().await, (true, true), "before");
    let reason = "PIPA Art 37 suspension";
    let suspend = SuspensionAction::Suspend { reason };
    let outcome = test.operator_set_processing_suspended(&learner, suspend, now, None);
    let outcome = outcome.await.expect("asked");
    assert!(matches!(outcome, SuspensionOutcome::Applied(_)));
    assert_eq!(is_found().await, (false, false), "suspended");
    let notified = system.notify_upcoming_meetings(now, DAY_MS).await;
    let notified = notified.expect("meeting notify").into_iter();
    let notified: Vec<String> = notified.map(|told| told.recipient_id).collect();
    assert!(!notified.contains(&learner), "nor told of the meeting");
    assert!(notified.contains(&admin), "who is not suspended is told");
}

/// `privacy_destruction_log` locks `kind`, `actor_channel`, and `reason` to canonical
/// closed sets via SQL `CHECK` constraints.
#[tokio::test]
async fn privacy_destruction_log_reason_check_rejects_arbitrary_values() {
    let test = common::setup().await;
    let now = wall_now_ms();
    let [_, _, by_operator] = BY_OPERATOR;
    let purged = "org_purged_operator";
    for (column, refused) in [
        ("reason", [BY_OPERATOR[0], "web_admin", "freeform PII"]),
        ("kind", ["organization_erased", "web_admin", by_operator]),
        ("actor_channel", [purged, "org_admin", by_operator]),
        ("reason", [purged, "web_admin", "organization_erasure"]),
    ] {
        let check = format!("privacy_destruction_log_{column}_check");
        let insert = destruction(&new_id(), refused, "NULL", now);
        let answer = test.execute_unchecked(&insert).await;
        let Err(StoreError::Database(sqlx::Error::Database(error))) = answer else {
            panic!("{check}: expected DB CHECK violation");
        };
        assert_eq!(error.code().as_deref(), Some("23514"), "{check}: {error}");
        assert_eq!(error.constraint(), Some(&*check), "{check}: {error}");
    }
    for canonical in [GRACE, BY_OPERATOR, SIGNUP] {
        let insert = destruction(&new_id(), canonical, "NULL", now);
        assert_eq!(run(&test, insert).await, 1, "{canonical:?}");
    }
}

//! Integration tests for exact microsecond keyset cursor pagination on
//! `Store::org_members` (with search `q`) and `Store::pending_org_deletions`.

use fvoci_model::org_deletion::PendingOrgDeletionCursor;
use fvoci_model::org_members::{OrgMemberCursor, OrgMembersPage};
use fvoci_model::{
    ApiTokenScope, MailOutcome, OrgRole, PersonName, PersonNameChange, Session, Tier, new_id,
};
use fvoci_store::{
    ClaimedMail, EDU_LINK_LIFETIME_MILLIS, EduConfirmOutcome, EduRequestOutcome, Erasing,
    GrantedWorkspace, Issuance, MailRenewal, OrgMembersFilter, ServerFence, Store, TokenToIssue,
};

use crate::account_erasure::erase;
use crate::calls::run;
use crate::common::{self, TestStore};
use crate::edu_and_stats::{admin, claim_next_mail, request_edu_at, verify_address};
use crate::rows::users;

const T0: i64 = 1_765_584_000_000;
const HOUR: i64 = 3_600_000;

/// The pair, the lesser identifier first.
fn in_order(a: String, b: String) -> (String, String) {
    if a < b { (a, b) } else { (b, a) }
}

/// Four members, the first and those whose joining is a microsecond apart or the same: in
/// the order of their joining.
async fn seed_cursor_members(test: &TestStore) -> [String; 4] {
    let names = ["member-first", "member-a", "member-b", "member-c"];
    let [first, a, b, tied] = users(test, names).await;
    let (smaller, larger) = in_order(a, b);
    let some = |text: &str| Some(text.to_owned());
    let korean = PersonNameChange {
        first_name: some("영환"),
        last_name: some("김"),
        latin_first_name: some("Younghwan"),
        latin_last_name: some("Kim"),
        ..PersonNameChange::default()
    };
    let wildcards = PersonNameChange {
        custom_name: some("100%_lead"),
        ..PersonNameChange::default()
    };
    for (user, name) in [(&larger, korean), (&tied, wildcards)] {
        let changed = test.change_person_name(user, &name).await;
        changed.expect("the name is set");
    }
    let email = "UPDATE users SET email = 'private-addr-only@example.test'";
    let email = format!("{email} WHERE id = '{larger}'");
    assert_eq!(run(&test.system(), email).await, 1, "an address");

    // The larger identifier is 1 us earlier than the smaller within the same ms, which the
    // last one ties.
    for (user, micros) in [
        (&first, "000000"),
        (&larger, "123456"),
        (&smaller, "123457"),
        (&tied, "123457"),
    ] {
        let joined = format!(
            "UPDATE organization_members SET created_at = \
             '2026-06-01 00:00:00.{micros}+00'::timestamptz \
             WHERE org_id = '{}' AND user_id = '{user}'",
            test.org_id
        );
        assert_eq!(run(test, joined).await, 1, "a member");
    }
    let (third, fourth) = in_order(smaller, tied);
    [first, larger, third, fourth]
}

async fn members(
    store: &Store,
    cursor: Option<&OrgMemberCursor>,
    q: Option<&str>,
    limit: u32,
) -> OrgMembersPage {
    let filter = OrgMembersFilter { cursor, q, limit };
    store.org_members(&filter).await.expect("members")
}

#[tokio::test]
async fn org_members_cursor_pagination_handles_sub_millisecond_timestamps_and_search() {
    let test = common::setup().await;
    let expected = seed_cursor_members(&test).await;
    let ids = |page: &OrgMembersPage| {
        let ids = page.members.iter().map(|member| member.user_id.clone());
        ids.collect::<Vec<_>>()
    };

    // Page one member at a time across the entire org.
    let (mut seen, mut cursor) = (Vec::new(), None::<OrgMemberCursor>);
    loop {
        let page = members(&test, cursor.as_ref(), None, 1).await;
        assert!(page.members.len() <= 1, "limit=1 returns at most 1 row");
        seen.extend(ids(&page));
        let Some(next) = page.next_cursor else { break };
        cursor = Some(next.parse().expect("valid cursor"));
    }
    assert_eq!(seen, expected, "exact microsecond order");

    // Search matches structured Korean name, Latin name (both orders), and literal `%_`,
    // never email.
    let lead = members(&test, None, Some("100%_"), 50).await;
    let [lead] = &lead.members[..] else {
        panic!("one whose name has the wildcards");
    };
    assert_eq!(lead.username, "member-c");
    let kim = Some(&expected[1]);
    for (query, found) in [
        ("김영환", kim),
        ("김 영환", kim),
        ("YOUNGHWAN", kim),
        ("Kim Younghwan", kim),
        ("Younghwan Kim", kim),
        ("100%_", Some(&lead.user_id)),
        ("private-addr-only", None),
        ("%lead", None),
    ] {
        let page = members(&test, None, Some(query), 50).await;
        assert!(ids(&page).iter().eq(found), "search q={query:?}");
        assert_eq!(page.next_cursor, None, "single page for q={query:?}");
    }

    // PersonName is decoded intact after shifting column offset for created_at.
    let page = members(&test, None, Some("김영환"), 10).await;
    let name = PersonName {
        first_name: "영환".to_owned(),
        last_name: "김".to_owned(),
        latin_first_name: "Younghwan".to_owned(),
        latin_last_name: "Kim".to_owned(),
        ..PersonName::default()
    };
    assert_eq!(page.members[0].name, name);
}

/// A new organization, whose deletion the user, its administrator, asked for at [`T0`] if
/// they are to: its identifier.
async fn organization_of(test: &TestStore, name: &str, admin: &str, is_asked: Asked) -> String {
    let (org, _) = common::organization(test, name).await;
    let store = test.for_org(&org).expect("org scope");
    let added = store.add_organization_member(admin, OrgRole::Admin).await;
    added.expect("an administrator");
    if matches!(is_asked, Asked::Yes) {
        let purge = T0 + 30 * 24 * HOUR;
        let asked = store.ask_org_deletion(admin, name, T0, purge).await;
        asked.expect("the deletion is scheduled");
    }
    org
}

/// Whether the deletion of an organization is asked for.
enum Asked {
    Yes,
    No,
}

#[tokio::test]
async fn pending_org_deletions_orders_by_purge_after_micros_and_excludes_non_pending() {
    let test = common::setup().await;
    let admin = common::user(&test, "org-owner").await;
    let org_a = organization_of(&test, "Pending A", &admin, Asked::Yes).await;
    let org_b = organization_of(&test, "Pending B", &admin, Asked::Yes).await;
    let live = organization_of(&test, "Still Live", &admin, Asked::No).await;
    let cancelled = organization_of(&test, "Cancelled", &admin, Asked::Yes).await;
    let store = test.for_org(&cancelled).expect("org scope");
    let cancelling = store.cancel_org_deletion(&admin, T0 + 1000).await;
    assert!(cancelling.expect("asked"), "it is cancelled");

    // Set purge_after 1 microsecond apart with larger UUID earlier in time.
    let (smaller, larger) = in_order(org_a, org_b);
    for (org, micros) in [(&larger, "500001"), (&smaller, "500002")] {
        let purge = format!(
            "UPDATE organizations SET purge_after = \
             '2026-07-01 00:00:00.{micros}+00'::timestamptz WHERE id = '{org}'"
        );
        assert_eq!(run(&test.system(), purge).await, 1, "an organization");
    }
    let (mut seen, mut cursor) = (Vec::new(), None::<PendingOrgDeletionCursor>);
    loop {
        let page = test.pending_org_deletions(cursor.as_ref(), 1).await;
        let page = page.expect("pending deletions");
        assert!(page.entries.len() <= 1, "limit=1 returns at most 1 row");
        for entry in page.entries {
            let asked = (entry.requested_by.as_ref(), entry.requested_at);
            assert_eq!(asked, (Some(&admin), T0));
            seen.push(entry.org_id);
        }
        let Some(next) = page.next_cursor else { break };
        cursor = Some(next.parse().expect("valid cursor"));
    }
    let what = format!("not the live ({live}) nor the cancelled ({cancelled})");
    assert_eq!(seen, [larger, smaller], "{what}");
}

#[tokio::test]
async fn pending_org_deletions_omits_erased_requester_id() {
    let test = common::setup().await;
    admin(&test, "keeper-admin").await;
    let requester = common::user(&test, "erased-requester").await;
    let name = "Scheduled Then Erased";
    let org = organization_of(&test, name, &requester, Asked::Yes).await;
    erase(&test, &requester, Erasing::AtOnce, T0 + 1).await;
    let page = test.pending_org_deletions(None, 50).await;
    let page = page.expect("pending deletions");
    let entry = page.entries.iter().find(|entry| entry.org_id == org);
    let entry = entry.expect("it remains pending after the erasure");
    let what = "erased requester account ID must not leak via requestedBy";
    assert_eq!(entry.requested_by, None, "{what}");
}

/// Whether a request for the plan for schools is pending, as it is asked for alone and as
/// the snapshot of the plan says.
async fn pends(test: &TestStore, now: i64) -> bool {
    let is_pending = test.has_pending_edu_request(now).await;
    let is_pending = is_pending.expect("asked");
    let plan = test.org_plan_with_edu(now).await.expect("snapshot");
    let of_plan = plan.has_pending_edu_request;
    assert_eq!(of_plan, is_pending, "both say the same at {now}");
    is_pending
}

/// Asks for the plan for schools as the administrator, and makes the link of the token
/// for the mail, which is claimed and not sent yet.
async fn edu_mail(
    test: &TestStore,
    fence: &ServerFence,
    admin: &str,
    token: &str,
    now: i64,
) -> ClaimedMail {
    let digest = "d".repeat(64);
    let request = [&test.org_id, admin, &digest, "prof@snu.ac.kr"];
    let asked = request_edu_at(test, request, now).await;
    assert_eq!(asked, EduRequestOutcome::Queued, "{token}");
    assert!(pends(test, now).await, "{token}: queued, before it is sent");
    let claimed = claim_next_mail(test, fence, now).await;
    let renewed = test.renew_edu_verification_link_for(fence, &claimed, token, now);
    let renewed = renewed.await.expect("renew");
    assert!(matches!(renewed, MailRenewal::Renewed(_)), "{token}");
    claimed
}

async fn finish(test: &TestStore, mail: &ClaimedMail, outcome: MailOutcome, now: i64) {
    let finished = test.finish_mail(mail, outcome, None, now).await;
    assert!(finished.expect("finished"), "mail marked {outcome:?}");
}

#[tokio::test]
async fn edu_pending_snapshot_tracks_queued_live_expired_and_demoted_states() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let asker = admin(&test, "edu-admin").await;
    let backup = admin(&test, "edu-backup").await;
    for user in [&asker, &backup] {
        verify_address(&test, user).await;
        let instance_admin = format!("UPDATE users SET is_admin = true WHERE id = '{user}'");
        assert_eq!(run(&test.system(), instance_admin).await, 1);
    }
    let initial = test.org_plan_with_edu(T0).await.expect("snapshot");
    assert_eq!(
        (initial.plan.tier, initial.edu_verified_at),
        (Tier::Free, None)
    );
    assert!(!pends(&test, T0).await, "nothing is asked for yet");

    let mail = edu_mail(&test, &fence, &asker, "edu-tok-digest", T0).await;
    finish(&test, &mail, MailOutcome::Sent, T0).await;
    assert!(pends(&test, T0 + HOUR).await, "live 24h link is pending");
    let after_25h = T0 + EDU_LINK_LIFETIME_MILLIS + HOUR;
    assert!(!pends(&test, after_25h).await, "expired 25h link is not");

    // Demoted requester is no longer pending even while the link is live.
    let set_role = async |role: OrgRole| {
        let changed = test.set_org_role(&asker, role, &backup).await;
        changed.expect("the role is set");
    };
    set_role(OrgRole::Member).await;
    assert!(!pends(&test, T0 + HOUR).await, "demoted admin request");

    // Re-promote and complete -> single snapshot sees EDU + verified_at + !pending.
    set_role(OrgRole::Admin).await;
    let at = T0 + 2 * HOUR;
    let completed = test.complete_edu_verification("edu-tok-digest", 2, at);
    let upgraded = EduConfirmOutcome::Upgraded {
        org_id: test.org_id.clone(),
    };
    assert_eq!(completed.await.expect("complete edu"), upgraded);
    let verified = test.org_plan_with_edu(at).await.expect("snapshot");
    let verified = (verified.plan.tier, verified.edu_verified_at);
    assert_eq!(verified, (Tier::Edu, Some(at)));
    assert!(!pends(&test, at).await, "it is verified");
}

#[tokio::test]
async fn edu_pending_excludes_failed_mail_delivery_and_keeps_null_open_and_sent() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = admin(&test, "edu-mail-admin").await;
    verify_address(&test, &admin).await;
    // Delivered mail (`sent`) keeps unexpired token pending; failed mail does not.
    for (outcome, is_pending, now) in [
        (MailOutcome::Refused, false, T0),
        (MailOutcome::Suppressed, false, T0 + 10_000),
        (MailOutcome::GivenUp, false, T0 + 20_000),
        (MailOutcome::Sent, true, T0 + 100_000),
    ] {
        let mail = edu_mail(&test, &fence, &admin, outcome.as_str(), now).await;
        assert!(pends(&test, now + 1).await, "open, to be {outcome:?}");
        finish(&test, &mail, outcome, now + 2).await;
        assert_eq!(pends(&test, now + 3).await, is_pending, "{outcome:?}");
    }

    // Unexpired token with `token_mail_id IS NULL` stays pending.
    let org = &test.org_id;
    let clear = "UPDATE edu_verification_requests SET token_mail_id = NULL";
    let clear = format!("{clear} WHERE org_id = '{org}'");
    assert_eq!(run(&test.system(), clear).await, 1);
    assert!(pends(&test, T0 + 100_004).await, "of no mail");
}

#[tokio::test]
async fn api_tokens_of_organization_returns_owner_identity_and_hides_erased_owner() {
    let test = common::setup().await;
    let owner = common::user(&test, "token-owner").await;
    let of_owner = async |set: &str| {
        let update = format!("UPDATE users SET {set} WHERE id = '{owner}'");
        assert_eq!(run(&test.system(), update).await, 1, "the owner");
    };
    of_owner("display_name = 'Token Owner Name'").await;
    let expires_at = T0 + 24 * HOUR;
    let session = Session {
        id: new_id(),
        user_id: owner.clone(),
        created_at: T0,
        last_used_at: T0,
        expires_at,
        ..Session::default()
    };
    let created = test.create_session(&session, &new_id(), "").await;
    assert!(created.expect("create session"), "session stored");
    let granted = [GrantedWorkspace {
        workspace_id: &test.workspace_id,
        org_id: &test.org_id,
    }];
    let (id, digest) = (new_id(), "1".repeat(64));
    let token = TokenToIssue {
        id: &id,
        user_id: &owner,
        session_id: &session.id,
        name: "Page Two Bot",
        token_prefix: "fvoci_pat_123456",
        token_digest: &digest,
        scope: ApiTokenScope::Read,
        workspaces: &granted,
        allow_personal_space: false,
        notify_self: false,
        created_at: T0,
        expires_at,
    };
    let issued = test.issue_api_token(&token).await.expect("issue token");
    assert!(matches!(issued, Issuance::Issued(_)), "token issued");

    // The one token is listed whoever its owner is, and names them until they are erased.
    let owner_shown = async || {
        let listed = test.api_tokens_of_organization(T0 + 1).await;
        let mut listed = listed.expect("listed");
        let token = listed.pop().expect("the token is listed");
        assert_eq!(listed.len(), 0, "one token");
        (token.owner_username, token.owner_display_name)
    };
    let named = ["token-owner", "Token Owner Name"].map(|name| Some(name.to_owned()));
    assert_eq!(owner_shown().await, named.into());
    of_owner("deleted_at = now(), erase_started_at = now(), erased_at = now()").await;
    assert_eq!(owner_shown().await, (None, None), "erased owner is hidden");
}

//! Store-level regression tests for calendar-feed revocation (A1-6), DAV OIDC origin &
//! `IdP` revocation (B1-1), live DAV plan cap (B1-3), and crash-resumed personal-space
//! erasure auditing (B1-5).

use fvoci_model::dav::{DavTokenAccess, DavTokenScope, DavTokenScopes};
use fvoci_model::{
    ApiTokenScope, Capability, EntitlementMode, LoginOrigin, PrivacyDestructionChannel,
    PrivacyDestructionKind, new_id,
};
use fvoci_store::dav::{DavTokenIssuance, NewDavTokenRow};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    CalendarFeedIssuance, Erasing, ErasureAudit, ErasureEnd, ErasureInitiator, GrantedWorkspace,
    Identity, Issuance, NewCalendarFeedToken, OrgDeletionAsked, OrgPurger, RegisterQuery, Removal,
    Store, StoreError, StoredProvider, TokenToIssue, Unlinked,
};

use super::{T0, join_as_admin, make_session, mark};
use crate::account_erasure::erase_from_organizations;
use crate::calls::{over_plan, run, waits_for_a_lock};
use crate::common::{self, TestStore};
use crate::provider_tokens::{provider, put};
use crate::webhooks::admin;

/// Who holds a session: the user, the session and the digest of its token.
#[derive(Clone, Copy)]
struct Holder<'a> {
    user_id: &'a str,
    session_id: &'a str,
    session_token_digest: &'a str,
}

const fn holder<'a>(user_id: &'a str, session_id: &'a str, digest: &'a str) -> Holder<'a> {
    Holder {
        user_id,
        session_id,
        session_token_digest: digest,
    }
}

/// A1-6: Sign-in-ending paths revoke `calendar_feed_tokens`, and `upsert_calendar_feed_token`
/// refuses ended or rotated sessions.
#[tokio::test]
async fn calendar_feed_revoked_on_sign_in_end_and_locks_issuing_session() {
    let test = common::setup().await;
    let alice = common::user(&test, "cal_rev_alice").await;
    let bob = common::user(&test, "cal_rev_bob").await;
    mark(&test, "users", &alice, "password_hash = 'pw-old'").await;
    let alice_session = make_session(&test, &alice, "alice-s1", None, T0).await;
    let bob_session = make_session(&test, &bob, "bob-s1", None, T0).await;
    let [of_alice, of_bob] = ["1", "2"].map(|digit| digit.repeat(64));
    let issue = async |holder: Holder<'_>, token_hash: &str, now: i64| {
        let token = NewCalendarFeedToken {
            user_id: holder.user_id,
            session_id: holder.session_id,
            session_token_digest: holder.session_token_digest,
            token_hash,
            now,
        };
        let issued = test.upsert_calendar_feed_token(token).await;
        issued.expect("asked")
    };
    let is_live = async |token_hash: &str| {
        let live = test.live_calendar_feed_token(token_hash).await;
        live.expect("asked").is_some()
    };
    let alice_holds = holder(&alice, &alice_session, "alice-s1");
    for (holder, hash) in [
        (alice_holds, &of_alice),
        (holder(&bob, &bob_session, "bob-s1"), &of_bob),
    ] {
        let issued = issue(holder, hash, T0).await;
        assert!(matches!(issued, CalendarFeedIssuance::Issued(_)));
    }

    let changed = test.change_user_password(
        &alice,
        "pw-old",
        "pw-new",
        &alice_session,
        "alice-s1-rotated",
    );
    assert!(changed.await.expect("pw change").is_some());
    let live = (is_live(&of_alice).await, is_live(&of_bob).await);
    assert_eq!(live, (false, true), "alice's is gone, bob's stays");
    let stale = issue(alice_holds, &of_alice, T0 + 100).await;
    assert!(matches!(stale, CalendarFeedIssuance::SessionEnded));
}

/// Issues a DAV token with the hash to the holder of a session.
async fn issue_dav(
    store: &Store,
    holder: Holder<'_>,
    token_hash: &[u8; 32],
    created_at: i64,
) -> Result<DavTokenIssuance, StoreError> {
    let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
    let token = NewDavTokenRow {
        id: &new_id(),
        user_id: holder.user_id,
        session_id: holder.session_id,
        session_token_digest: holder.session_token_digest,
        workspace_id: None,
        name: "DAV",
        token_prefix: &format!("fvoci_dav_{:06x}", token_hash[0]),
        token_hash,
        scopes: &scopes,
        access: DavTokenAccess::ReadWrite,
        created_at,
        expires_at: None,
    };
    store.create_dav_token(token).await
}

/// Issues the DAV token, which nothing refuses.
async fn issued_dav(store: &Store, holder: Holder<'_>, token_hash: &[u8; 32]) {
    let issued = issue_dav(store, holder, token_hash, T0).await;
    let is_issued = matches!(issued.expect("asked"), DavTokenIssuance::Issued(_));
    assert!(is_issued, "a DAV token is issued");
}

/// Whether the DAV token with the hash, which there is, is revoked.
async fn is_revoked(test: &TestStore, token_hash: &[u8; 32]) -> bool {
    let found = test.lookup_dav_token_by_hash(token_hash).await;
    let token = found.expect("looked up").expect("the token's row");
    token.revoked_at.is_some()
}

/// Where a session of Alice's at the provider came from.
fn origin(provider: &StoredProvider) -> LoginOrigin {
    LoginOrigin {
        provider_id: provider.id.clone(),
        org_id: provider.org_id.clone(),
        issuer: provider.issuer.clone(),
        subject: "sub-alice".to_owned(),
        revision: provider.revision,
    }
}

/// B1-1: DAV tokens persist OIDC `LoginOrigin`, refuse stale-revision issuance, and revoke
/// on provider revision change and cross-org identity unlinking.
#[tokio::test]
async fn dav_tokens_persist_origin_and_follow_idp_revocation() {
    let test = common::setup().await;
    let alice = admin(&test, "dav_idp_alice").await;
    mark(&test, "users", &alice, "password_hash = 'pw'").await;
    let first = put(&test, &provider("https://idp.example"), None, &alice).await;
    let identity = Identity {
        issuer: &first.issuer,
        subject: "sub-alice",
    };
    let tied = test
        .add_identity(&alice, identity, "alice@idp.example")
        .await;
    tied.expect("tie identity");
    let by_provider = make_session(&test, &alice, "sso-dig-1", Some(origin(&first)), T0).await;
    let by_provider = holder(&alice, &by_provider, "sso-dig-1");
    let by_password = make_session(&test, &alice, "pw-dig-1", None, T0).await;
    let by_password = holder(&alice, &by_password, "pw-dig-1");
    let [of_provider, of_password, stale, of_own_space] =
        [0xA1, 0xA2, 0xA3, 0xA4].map(|byte| [byte; 32]);
    issued_dav(&test, by_provider, &of_provider).await;
    issued_dav(&test, by_password, &of_password).await;
    let live = test.lookup_dav_token_by_hash(&of_provider).await;
    let live = live.expect("looked up").expect("found");
    assert_eq!(live.origin_provider_id.as_ref(), Some(&first.id));
    assert_eq!((live.created_at, live.revoked_at), (T0, None));

    // Rotating the provider secret bumps revision, revoking SSO DAV tokens while keeping PW live.
    let mut updated = first.clone();
    updated.sealed_client_secret = "new-secret".to_owned();
    let second = put(&test, &updated, Some(&first), &alice).await;
    assert_ne!(second.revision, first.revision);
    assert!(is_revoked(&test, &of_provider).await, "of the provider");
    assert!(!is_revoked(&test, &of_password).await, "of the password");
    let refused = issue_dav(&test, by_provider, &stale, T0 + 10).await;
    let is_stale = matches!(refused, Ok(DavTokenIssuance::ProviderChanged));
    assert!(is_stale, "a session at an older revision gets none");

    // Unlinking the identity revokes what it was given in another organization.
    let anew = make_session(&test, &alice, "sso-dig-2", Some(origin(&second)), T0 + 20).await;
    let (own, _) = common::in_own_space(&test, &alice).await;
    issued_dav(&own, holder(&alice, &anew, "sso-dig-2"), &of_own_space).await;
    let unlinked = test.unlink_identity(&alice, "pw", identity).await;
    assert!(matches!(unlinked.expect("asked"), Unlinked::Removed(_)));
    assert!(is_revoked(&test, &of_own_space).await, "of one's own space");
}

/// B1-3: `Store::create_dav_token` re-reads live `max_api_tokens_per_member` under
/// `LockRank::OrgPlan` and returns `StoreError::OverPlan(MaxApiTokensPerMember)`.
#[tokio::test]
async fn dav_tokens_enforce_live_plan_under_org_plan_lock() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "dav_plan_alice").await;
    let session = make_session(&test, &alice, "plan-dig-1", None, T0).await;
    let org_id = &test.org_id;
    let one = format!(
        "UPDATE org_entitlements SET max_api_tokens_per_member = 1 WHERE org_id = '{org_id}'"
    );
    assert_eq!(run(&test.system(), one).await, 1, "a plan");
    let alice_holds = holder(&alice, &session, "plan-dig-1");
    issued_dav(&test, alice_holds, &[0xB1; 32]).await;
    let over = issue_dav(&test, alice_holds, &[0xB2; 32], T0 + 10).await;
    over_plan(over, Capability::MaxApiTokensPerMember, "a second token");
}

/// B1-5: Crash-resumed account erasure persists `erase_personal_space = true` when the
/// personal space is destroyed, logs `personalSpace: true` even when fallback audit says
/// `false`, and resets `erase_personal_space = false` on tombstone completion.
#[tokio::test]
async fn crash_resumed_erasure_preserves_personal_space_destroyed_flag() {
    let test = common::setup().await;
    let operator = admin(&test, "b15_admin").await;
    let target = common::user(&test, "b15_target").await;
    let (system, at_once) = (test.system(), Erasing::AtOnce);
    let initiator = ErasureInitiator::operator_web(&operator);
    let begun = system.begin_account_erasure_with_initiator(&target, T0, at_once, &initiator);
    begun.await.expect("begin erasure");
    let is_space_destroyed = async || {
        let initiator = system.erasure_initiator(&target).await;
        let initiator = initiator.expect("read").expect("it is kept");
        initiator.personal_space_destroyed
    };
    erase_from_organizations(&test, &target, at_once).await;
    assert!(is_space_destroyed().await, "kept until the end");

    let fallback = ErasureAudit {
        kind: PrivacyDestructionKind::AccountErasedGrace,
        actor_channel: PrivacyDestructionChannel::Housekeeping,
        actor_user_id: None,
        personal_space_destroyed: false,
    };
    let ended = system.finish_account_erasure_with_audit(&target, T0 + 50, fallback, None);
    assert_eq!(ended.await.expect("finish erasure"), ErasureEnd::Erased);
    let destroyed = test.list_privacy_destructions(RegisterQuery::default());
    let mut destroyed = destroyed.await.expect("destructions").entries.into_iter();
    let by_operator = PrivacyDestructionKind::AccountErasedOperator;
    let entry = destroyed.find(|entry| entry.kind == by_operator);
    let entry = entry.expect("operator destruction entry");
    assert_eq!(entry.destroyed_items["personalSpace"], true);
    assert!(!is_space_destroyed().await, "reset with the tombstone");
}

/// An organization that Alice administers and has signed in to through its provider.
struct SsoOrg {
    store: Store,
    provider: StoredProvider,
    name: String,
    alice: String,
    session: String,
    digest: String,
}

impl SsoOrg {
    async fn start(test: &TestStore, alice: &str, name: &str) -> Self {
        let (org_id, _) = common::organization(test, name).await;
        let store = test.for_org(&org_id).expect("an organization");
        join_as_admin(&store, &org_id, alice).await;
        let issuer = provider(&format!("https://{name}.example"));
        let provider = put(&store, &issuer, None, alice).await;
        let digest = format!("{name}-digest");
        let session = make_session(test, alice, &digest, Some(origin(&provider)), T0).await;
        Self {
            store,
            provider,
            name: name.to_owned(),
            alice: alice.to_owned(),
            session,
            digest,
        }
    }

    fn holder(&self) -> Holder<'_> {
        holder(&self.alice, &self.session, &self.digest)
    }

    async fn ask_deletion(&self) {
        let (alice, name) = (&self.alice, &self.name);
        let asked = self.store.ask_org_deletion(alice, name, T0, T0 + 1_000);
        let is_scheduled = matches!(asked.await.expect("asked"), OrgDeletionAsked::Scheduled(_));
        assert!(is_scheduled, "the deletion of {name}");
    }

    /// Purges the organization, which there is.
    async fn purge(&self) {
        let by = OrgPurger::Housekeeping;
        let purged = self.store.purge_organization(by, T0 + 2_000).await;
        assert!(purged.expect("purged").is_some(), "{} is purged", self.name);
    }
}

/// Item 1 (a): Deleting an OIDC provider (`Store::delete_oidc_provider`, which hands the
/// removal to `dav::follow_provider`) revokes SSO DAV tokens across orgs while keeping
/// password-origin DAV tokens live.
#[tokio::test]
async fn oidc_provider_removal_revokes_sso_dav_tokens() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_item1a_alice").await;
    let (own, _) = common::in_own_space(&test, &alice).await;
    let by_password = make_session(&test, &alice, "r1-pw-dig", None, T0).await;
    let by_password = holder(&alice, &by_password, "r1-pw-dig");
    let org = SsoOrg::start(&test, &alice, "idp-del").await;
    let [same, across, of_password] = [0xC1, 0xC2, 0xC3].map(|byte| [byte; 32]);
    issued_dav(&org.store, org.holder(), &same).await;
    issued_dav(&own, org.holder(), &across).await;
    issued_dav(&own, by_password, &of_password).await;

    let removed = org.store.delete_oidc_provider(&alice).await;
    let removed = removed.expect("delete provider");
    let is_removed =
        matches!(removed, Removal::Removed { provider, .. } if provider.id == org.provider.id);
    assert!(is_removed, "the provider is removed");
    for (token, revoked) in [(same, true), (across, true), (of_password, false)] {
        assert_eq!(is_revoked(&test, &token).await, revoked);
    }
}

/// Item 1 (b): Purging org A (`org_erasure.rs:128`) revokes cross-org and personal-space
/// DAV tokens issued from org A's SSO session.
#[tokio::test]
async fn org_purge_revokes_cross_org_sso_dav_tokens() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_item1b_alice").await;
    let (own, _) = common::in_own_space(&test, &alice).await;
    let org = SsoOrg::start(&test, &alice, "idp-purge").await;
    let tokens = [0xD1, 0xD2].map(|byte| [byte; 32]);
    for (store, token) in [&*test, &own].into_iter().zip(&tokens) {
        issued_dav(store, org.holder(), token).await;
    }
    org.ask_deletion().await;
    org.purge().await;
    for (token, whose) in tokens.iter().zip(["org B", "personal space"]) {
        assert!(is_revoked(&test, token).await, "{whose}: not revoked");
    }
}

/// What stores a DAV token and an API token of Alice's in the test's organization, both
/// made through the provider of another.
fn late_tokens(test: &TestStore, org: &SsoOrg, dav_hash: &[u8; 32], digest: &str) -> String {
    let [dav, pat] = [new_id(), new_id()];
    let (org_id, alice, provider) = (&test.org_id, &org.alice, &org.provider);
    let (id, revision, issuer) = (&provider.id, provider.revision, &provider.issuer);
    let (at, ends) = (time_sql(T0 + 50), time_sql(T0 + 86_400_000));
    let hash = format!("{:02x}", dav_hash[0]).repeat(32);
    let columns = "origin_provider_id, origin_provider_revision, origin_issuer, origin_subject";
    let came_from = format!("'{id}', {revision}, '{issuer}', 'sub-alice'");
    format!(
        "INSERT INTO dav_tokens (id, org_id, user_id, name, token_prefix, token_hash, scopes, \
         access, {columns}, created_at) VALUES ('{dav}', '{org_id}', '{alice}', 'Late DAV', \
         'fvoci_dav_late01', '\\x{hash}', '[\"dav\"]', 'read_write', {came_from}, {at}); \
         INSERT INTO api_tokens (id, user_id, name, token_prefix, token_hash, scope, \
         allow_personal_space, notify_self, {columns}, created_at, expires_at) VALUES \
         ('{pat}', '{alice}', 'Late PAT', 'fvoci_pat_late01', '{digest}', 'read', false, false, \
         {came_from}, {at}, {ends})"
    )
}

/// Item 1 (c): Org A purge locks `oidc_providers` `FOR UPDATE` before session deletion and
/// token revocation: a purge waits for who holds the provider `FOR SHARE`, and revokes the
/// tokens that one leaves behind.
#[tokio::test]
async fn an_org_purge_waits_for_the_provider_and_revokes_what_was_issued_meanwhile() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_lock_alice").await;
    let org = SsoOrg::start(&test, &alice, "idp-lock").await;
    org.ask_deletion().await;
    let mut sharing = common::connect_past_the_store(&test.database_connection()).await;
    let id = &org.provider.id;
    let share = format!("BEGIN; SELECT id FROM oidc_providers WHERE id = '{id}' FOR SHARE");
    let held = sqlx::raw_sql(sqlx::AssertSqlSafe(share));
    held.execute(&mut sharing)
        .await
        .expect("the provider is held");
    let (dav_hash, digest) = ([0xEE; 32], "r2-late-cross-org-pat-digest");
    // Insert cross-org DAV and API tokens referencing the provider INSIDE the held
    // `FOR SHARE` tx while `purge_organization` is already blocked. If purge only blocked
    // on the cascade inside `DELETE FROM organizations` (after revocation already ran),
    // these newly-committed tokens would survive unrevoked; blocking up front on
    // `oidc_providers FOR UPDATE` guarantees READ COMMITTED revocation sees and revokes them.
    let late = late_tokens(&test, &org, &dav_hash, digest);
    let purging = tokio::spawn(async move { org.purge().await });
    waits_for_a_lock(&test).await;
    assert!(!purging.is_finished(), "the purge waits for the provider");
    let late = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("{late}; COMMIT")));
    late.execute(&mut sharing).await.expect("two late tokens");
    purging
        .await
        .expect("the purge ends once the lock is released");
    assert!(is_revoked(&test, &dav_hash).await, "the late DAV token");
    let live = test.live_api_token(digest, T0 + 100).await;
    assert!(live.expect("asked").is_none(), "the late API token");
}

/// Item 1 (c): concurrent cross-org DAV / API token issuance to org B can never leave a live
/// token after org A is purged.
#[tokio::test]
async fn concurrent_org_purge_and_cross_org_token_issuance_leaves_no_live_token() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_race_alice").await;
    let ws_b = common::workspace_of(&test, &[&alice]).await;
    let workspaces = [GrantedWorkspace {
        workspace_id: &ws_b,
        org_id: &test.org_id,
    }];
    for round in 0_u8..8 {
        let org = SsoOrg::start(&test, &alice, &format!("idp-race-{round}")).await;
        org.ask_deletion().await;
        let (dav_hash, digest) = ([0xE0 + round; 32], format!("r1-pat-digest-{round}"));
        let id = new_id();
        let token = TokenToIssue {
            id: &id,
            user_id: &alice,
            session_id: &org.session,
            name: "Race PAT",
            token_prefix: "fvoci_pat_race01",
            token_digest: &digest,
            scope: ApiTokenScope::Read,
            workspaces: &workspaces,
            allow_personal_space: false,
            notify_self: false,
            created_at: T0 + 50,
            expires_at: T0 + 86_400_000,
        };
        let ((), dav, pat) = tokio::join!(
            org.purge(),
            issue_dav(&test, org.holder(), &dav_hash, T0 + 50),
            test.issue_api_token(&token),
        );
        match dav.expect("dav ok") {
            DavTokenIssuance::ProviderChanged | DavTokenIssuance::SessionEnded => {}
            DavTokenIssuance::Issued(_) => {
                let is_revoked = is_revoked(&test, &dav_hash).await;
                assert!(is_revoked, "round {round}: the DAV token survived");
            }
            DavTokenIssuance::LimitReached { .. } => panic!("round {round}: too many"),
        }
        match pat.expect("pat ok") {
            Issuance::ProviderChanged | Issuance::SessionEnded => {}
            Issuance::Issued(_) => {
                let live = test.live_api_token(&digest, T0 + 100).await;
                let is_gone = live.expect("asked").is_none();
                assert!(is_gone, "round {round}: the API token survived");
            }
            Issuance::NoLongerWorksIn(_) | Issuance::TooMany => {
                panic!("round {round}: refused for another reason")
            }
        }
    }
}

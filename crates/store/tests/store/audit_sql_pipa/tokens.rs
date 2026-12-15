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
    Identity, Issuance, NewCalendarFeedToken, OrgDeletionAsked, OrgPurger, OverPlan, RegisterQuery,
    Removal, Store, StoreError, TokenToIssue, Unlinked,
};

use super::{T0, make_session};
use crate::common;
use crate::provider_tokens::{provider, put};
use crate::webhooks::admin;

/// A1-6: Sign-in-ending paths revoke `calendar_feed_tokens`, and `upsert_calendar_feed_token`
/// refuses ended or rotated sessions.
#[tokio::test]
async fn calendar_feed_revoked_on_sign_in_end_and_locks_issuing_session() {
    let test = common::setup().await;
    let alice = common::user(&test, "cal_rev_alice").await;
    let bob = common::user(&test, "cal_rev_bob").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = 'pw-old' WHERE id = '{alice}'"
        ))
        .await
        .expect("seed pw");

    let alice_sess = make_session(&test, &alice, "alice-s1", None, T0).await;
    let bob_sess = make_session(&test, &bob, "bob-s1", None, T0).await;
    let hash_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let hash_b = "2222222222222222222222222222222222222222222222222222222222222222";

    assert!(matches!(
        test.upsert_calendar_feed_token(NewCalendarFeedToken {
            user_id: &alice,
            session_id: &alice_sess,
            session_token_digest: "alice-s1",
            token_hash: hash_a,
            now: T0,
        })
        .await
        .expect("issue alice"),
        CalendarFeedIssuance::Issued(_)
    ));
    assert!(matches!(
        test.upsert_calendar_feed_token(NewCalendarFeedToken {
            user_id: &bob,
            session_id: &bob_sess,
            session_token_digest: "bob-s1",
            token_hash: hash_b,
            now: T0,
        })
        .await
        .expect("issue bob"),
        CalendarFeedIssuance::Issued(_)
    ));

    assert!(
        test.change_user_password(&alice, "pw-old", "pw-new", &alice_sess, "alice-s1-rotated")
            .await
            .expect("pw change")
            .is_some()
    );
    assert_eq!(
        test.live_calendar_feed_token(hash_a)
            .await
            .expect("alice gone"),
        None
    );
    assert!(
        test.live_calendar_feed_token(hash_b)
            .await
            .expect("bob stays")
            .is_some()
    );
    assert_eq!(
        test.upsert_calendar_feed_token(NewCalendarFeedToken {
            user_id: &alice,
            session_id: &alice_sess,
            session_token_digest: "alice-s1",
            token_hash: hash_a,
            now: T0 + 100,
        })
        .await
        .expect("stale digest refused"),
        CalendarFeedIssuance::SessionEnded
    );
    test.teardown().await;
}

struct DavIssue<'a> {
    user_id: &'a str,
    session_id: &'a str,
    session_digest: &'a str,
    name: &'a str,
    prefix: &'a str,
    hash: &'a [u8; 32],
    at: i64,
}

async fn issue_dav_on(store: &Store, req: DavIssue<'_>) -> Result<DavTokenIssuance, StoreError> {
    let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
    store
        .create_dav_token(NewDavTokenRow {
            id: &new_id(),
            user_id: req.user_id,
            session_id: req.session_id,
            session_token_digest: req.session_digest,
            workspace_id: None,
            name: req.name,
            token_prefix: req.prefix,
            token_hash: req.hash,
            scopes: &scopes,
            access: DavTokenAccess::ReadWrite,
            created_at: req.at,
            expires_at: None,
        })
        .await
}

async fn check_unlink_revokes_cross_org_dav(
    test: &crate::common::TestStore,
    alice: &str,
    second: &fvoci_store::StoredProvider,
    identity: Identity<'_>,
) {
    let login2 = LoginOrigin {
        provider_id: second.id.clone(),
        org_id: second.org_id.clone(),
        issuer: second.issuer.clone(),
        subject: "sub-alice".to_owned(),
        revision: second.revision,
    };
    let sso_sess2 = make_session(test, alice, "sso-dig-2", Some(login2), T0 + 20).await;
    let (own_store, _) = common::in_own_space(test, alice).await;
    let h_own = [0xA4_u8; 32];
    assert!(
        matches!(
            issue_dav_on(
                &own_store,
                DavIssue {
                    user_id: alice,
                    session_id: &sso_sess2,
                    session_digest: "sso-dig-2",
                    name: "Cross-org SSO DAV",
                    prefix: "fvoci_dav_own001",
                    hash: &h_own,
                    at: T0 + 20,
                },
            )
            .await
            .expect("own space sso dav"),
            DavTokenIssuance::Issued(_)
        ),
        "cross-org SSO DAV token must issue"
    );
    assert!(
        matches!(
            test.unlink_identity(alice, "pw", identity)
                .await
                .expect("unlink"),
            Unlinked::Removed(_)
        ),
        "unlinking OIDC identity must succeed"
    );
    assert!(
        test.lookup_dav_token_by_hash(&h_own)
            .await
            .expect("lookup after unlink")
            .expect("row")
            .revoked_at
            .is_some(),
        "cross-org SSO DAV token must be revoked after identity unlink"
    );
}

/// B1-1: DAV tokens persist OIDC `LoginOrigin`, refuse stale-revision issuance, and revoke
/// on provider revision change and cross-org identity unlinking.
#[tokio::test]
async fn dav_tokens_persist_origin_and_follow_idp_revocation() {
    let test = common::setup().await;
    let alice = admin(&test, "dav_idp_alice").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = 'pw' WHERE id = '{alice}'"
        ))
        .await
        .expect("give alice password");

    let first = put(&test, &provider("https://idp.example"), None, &alice).await;
    let identity = Identity {
        issuer: &first.issuer,
        subject: "sub-alice",
    };
    test.add_identity(&alice, identity, "alice@idp.example")
        .await
        .expect("tie identity");

    let login = LoginOrigin {
        provider_id: first.id.clone(),
        org_id: first.org_id.clone(),
        issuer: first.issuer.clone(),
        subject: "sub-alice".to_owned(),
        revision: first.revision,
    };
    let sso_sess = make_session(&test, &alice, "sso-dig-1", Some(login), T0).await;
    let pw_sess = make_session(&test, &alice, "pw-dig-1", None, T0).await;
    let (h_sso, h_pw) = ([0xA1_u8; 32], [0xA2_u8; 32]);

    for req in [
        DavIssue {
            user_id: &alice,
            session_id: &sso_sess,
            session_digest: "sso-dig-1",
            name: "SSO DAV",
            prefix: "fvoci_dav_sso001",
            hash: &h_sso,
            at: T0,
        },
        DavIssue {
            user_id: &alice,
            session_id: &pw_sess,
            session_digest: "pw-dig-1",
            name: "PW DAV",
            prefix: "fvoci_dav_pw0001",
            hash: &h_pw,
            at: T0,
        },
    ] {
        assert!(matches!(
            issue_dav_on(&test, req).await.expect("issue dav"),
            DavTokenIssuance::Issued(_)
        ));
    }

    let live = test
        .lookup_dav_token_by_hash(&h_sso)
        .await
        .expect("lookup")
        .expect("found");
    assert_eq!(live.origin_provider_id.as_deref(), Some(first.id.as_str()));
    assert_eq!(live.created_at, T0);
    assert!(live.revoked_at.is_none());

    // Rotating the provider secret bumps revision, revoking SSO DAV tokens while keeping PW live.
    let mut updated = first.clone();
    updated.sealed_client_secret = "new-secret".to_owned();
    let second = put(&test, &updated, Some(&first), &alice).await;
    assert_ne!(second.revision, first.revision);
    assert!(
        test.lookup_dav_token_by_hash(&h_sso)
            .await
            .expect("lookup after rev")
            .expect("row")
            .revoked_at
            .is_some()
    );
    assert!(
        test.lookup_dav_token_by_hash(&h_pw)
            .await
            .expect("pw lookup")
            .expect("row")
            .revoked_at
            .is_none()
    );
    assert_eq!(
        issue_dav_on(
            &test,
            DavIssue {
                user_id: &alice,
                session_id: &sso_sess,
                session_digest: "sso-dig-1",
                name: "Stale SSO",
                prefix: "fvoci_dav_stale1",
                hash: &[0xA3_u8; 32],
                at: T0 + 10,
            },
        )
        .await
        .expect("stale provider check"),
        DavTokenIssuance::ProviderChanged
    );

    check_unlink_revokes_cross_org_dav(&test, &alice, &second, identity).await;
    test.teardown().await;
}

/// B1-3: `Store::create_dav_token` re-reads live `max_api_tokens_per_member` under
/// `LockRank::OrgPlan` and returns `StoreError::OverPlan(MaxApiTokensPerMember)`.
#[tokio::test]
async fn dav_tokens_enforce_live_plan_under_org_plan_lock() {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    let alice = admin(&test, "dav_plan_alice").await;
    let sess = make_session(&test, &alice, "plan-dig-1", None, T0).await;

    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET max_api_tokens_per_member = 1 WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("cap 1");

    assert!(matches!(
        issue_dav_on(
            &test,
            DavIssue {
                user_id: &alice,
                session_id: &sess,
                session_digest: "plan-dig-1",
                name: "First",
                prefix: "fvoci_dav_plan01",
                hash: &[0xB1_u8; 32],
                at: T0,
            },
        )
        .await
        .expect("first token ok"),
        DavTokenIssuance::Issued(_)
    ));

    let over = issue_dav_on(
        &test,
        DavIssue {
            user_id: &alice,
            session_id: &sess,
            session_digest: "plan-dig-1",
            name: "Second",
            prefix: "fvoci_dav_plan02",
            hash: &[0xB2_u8; 32],
            at: T0 + 10,
        },
    )
    .await;
    assert!(
        matches!(
            over,
            Err(StoreError::OverPlan(OverPlan::Limit(
                Capability::MaxApiTokensPerMember
            )))
        ),
        "expected OverPlan(MaxApiTokensPerMember) when exceeding token limit"
    );
    test.teardown().await;
}

/// B1-5: Crash-resumed account erasure persists `erase_personal_space = true` when the
/// personal space is destroyed, logs `personalSpace: true` even when fallback audit says
/// `false`, and resets `erase_personal_space = false` on tombstone completion.
#[tokio::test]
async fn crash_resumed_erasure_preserves_personal_space_destroyed_flag() {
    let test = common::setup().await;
    let admin_id = admin(&test, "b15_admin").await;
    let target = common::user(&test, "b15_target").await;

    let initiator = ErasureInitiator::operator_web(&admin_id);
    test.system()
        .begin_account_erasure_with_initiator(&target, T0, Erasing::AtOnce, &initiator)
        .await
        .expect("begin erasure");

    for org_id in test
        .organizations_of_account(&target)
        .await
        .expect("target orgs")
    {
        test.for_org(&org_id)
            .expect("org handle")
            .erase_account_from_organization(&target, Erasing::AtOnce)
            .await
            .expect("erase from org");
    }

    let persisted = test
        .system()
        .erasure_initiator(&target)
        .await
        .expect("read initiator")
        .expect("initiator persisted");
    assert!(persisted.personal_space_destroyed);

    let ended = test
        .system()
        .finish_account_erasure_with_audit(
            &target,
            T0 + 50,
            ErasureAudit {
                kind: PrivacyDestructionKind::AccountErasedGrace,
                actor_channel: PrivacyDestructionChannel::Housekeeping,
                actor_user_id: None,
                personal_space_destroyed: false,
            },
            None,
        )
        .await
        .expect("finish erasure");
    assert_eq!(ended, ErasureEnd::Erased);

    let dest = test
        .list_privacy_destructions(RegisterQuery::default())
        .await
        .expect("destructions");
    let entry = dest
        .entries
        .iter()
        .find(|e| e.kind == PrivacyDestructionKind::AccountErasedOperator)
        .expect("operator destruction entry");
    assert_eq!(
        entry.destroyed_items["personalSpace"],
        serde_json::json!(true),
        "personalSpace must be recorded as true in privacy destruction audit"
    );
    let after = test
        .system()
        .erasure_initiator(&target)
        .await
        .expect("read after finish")
        .expect("initiator stays");
    assert!(!after.personal_space_destroyed);
    test.teardown().await;
}

async fn wait_for_lock(test: &crate::common::TestStore) -> bool {
    let waiting = test
        .texts_unchecked(
            "SELECT count(*)::text FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock'",
        )
        .await
        .expect("activity");
    waiting != ["0"]
}

async fn setup_disposable_sso_org(
    test: &crate::common::TestStore,
    alice: &str,
    name: &str,
    issuer: &str,
    digest: &str,
    at: i64,
) -> (String, fvoci_store::StoredProvider, String) {
    let (org_a, _ws_a) = common::organization(&test.store, name).await;
    let store_a = test.for_org(&org_a).expect("org_a handle");
    store_a
        .execute_unchecked(&format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org_a}', '{alice}', 'admin', {})",
            time_sql(at)
        ))
        .await
        .expect("alice admin of org_a");
    let prov = put(&store_a, &provider(issuer), None, alice).await;
    let login = LoginOrigin {
        provider_id: prov.id.clone(),
        org_id: prov.org_id.clone(),
        issuer: prov.issuer.clone(),
        subject: "sub-alice".to_owned(),
        revision: prov.revision,
    };
    let sess = make_session(test, alice, digest, Some(login), at).await;
    (org_a, prov, sess)
}

/// Item 1 (a): Deleting an OIDC provider (`oidc.rs:227`) revokes SSO DAV tokens across orgs
/// while keeping password-origin DAV tokens live.
#[tokio::test]
async fn oidc_provider_removal_revokes_sso_dav_tokens() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_item1a_alice").await;
    let (own_store, _) = common::in_own_space(&test, &alice).await;
    let pw_sess = make_session(&test, &alice, "r1-pw-dig", None, T0).await;

    let (org_del, prov_del, sess_del) = setup_disposable_sso_org(
        &test,
        &alice,
        "Provider Del Org",
        "https://idp-del.example",
        "r1-sso-del",
        T0,
    )
    .await;
    let store_del = test.for_org(&org_del).expect("org_del handle");
    let (h_same, h_cross, h_pw) = ([0xC1_u8; 32], [0xC2_u8; 32], [0xC3_u8; 32]);
    for (store, sess, dig, name, prefix, hash) in [
        (
            &store_del,
            &sess_del,
            "r1-sso-del",
            "Same",
            "fvoci_dav_del001",
            &h_same,
        ),
        (
            &own_store,
            &sess_del,
            "r1-sso-del",
            "Cross",
            "fvoci_dav_del002",
            &h_cross,
        ),
        (
            &own_store,
            &pw_sess,
            "r1-pw-dig",
            "PW",
            "fvoci_dav_del003",
            &h_pw,
        ),
    ] {
        assert!(matches!(
            issue_dav_on(
                store,
                DavIssue {
                    user_id: &alice,
                    session_id: sess,
                    session_digest: dig,
                    name,
                    prefix,
                    hash,
                    at: T0,
                },
            )
            .await
            .expect("issue"),
            DavTokenIssuance::Issued(_)
        ));
    }
    assert!(matches!(
        store_del
            .delete_oidc_provider(&alice)
            .await
            .expect("delete provider"),
        Removal::Removed { provider: p, .. } if p.id == prov_del.id
    ));
    assert!(
        test.lookup_dav_token_by_hash(&h_same)
            .await
            .expect("same")
            .expect("row")
            .revoked_at
            .is_some()
    );
    assert!(
        test.lookup_dav_token_by_hash(&h_cross)
            .await
            .expect("cross")
            .expect("row")
            .revoked_at
            .is_some()
    );
    assert!(
        test.lookup_dav_token_by_hash(&h_pw)
            .await
            .expect("pw")
            .expect("row")
            .revoked_at
            .is_none()
    );
    test.teardown().await;
}

/// Item 1 (b): Purging org A (`org_erasure.rs:128`) revokes cross-org and personal-space
/// DAV tokens issued from org A's SSO session.
#[tokio::test]
async fn org_purge_revokes_cross_org_sso_dav_tokens() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_item1b_alice").await;
    let (own_store, _) = common::in_own_space(&test, &alice).await;

    let (org_a, _prov_a, sess_a) = setup_disposable_sso_org(
        &test,
        &alice,
        "Purge Source Org",
        "https://idp-purge.example",
        "r1-sso-purge",
        T0,
    )
    .await;
    let store_a = test.for_org(&org_a).expect("org_a handle");
    let (h_org_b, h_personal) = ([0xD1_u8; 32], [0xD2_u8; 32]);
    for (store, name, prefix, hash) in [
        (&*test, "OrgB DAV", "fvoci_dav_prg001", &h_org_b),
        (&own_store, "Personal DAV", "fvoci_dav_prg002", &h_personal),
    ] {
        assert!(matches!(
            issue_dav_on(
                store,
                DavIssue {
                    user_id: &alice,
                    session_id: &sess_a,
                    session_digest: "r1-sso-purge",
                    name,
                    prefix,
                    hash,
                    at: T0,
                },
            )
            .await
            .expect("issue cross-org dav"),
            DavTokenIssuance::Issued(_)
        ));
    }
    let asked = store_a
        .ask_org_deletion(&alice, "Purge Source Org", T0, T0 + 1_000)
        .await
        .expect("ask org_a deletion");
    assert!(matches!(asked, OrgDeletionAsked::Scheduled(_)));
    assert!(
        store_a
            .purge_organization(OrgPurger::Housekeeping, T0 + 2_000)
            .await
            .expect("purge org_a")
            .is_some()
    );
    for (label, hash) in [("org B", &h_org_b), ("personal space", &h_personal)] {
        assert!(
            test.lookup_dav_token_by_hash(hash)
                .await
                .expect(label)
                .expect("row")
                .revoked_at
                .is_some(),
            "{label} SSO DAV token must be revoked after org A purge"
        );
    }
    test.teardown().await;
}

async fn insert_late_cross_org_tokens(
    holder: &mut sqlx::postgres::PgConnection,
    org_id: &str,
    alice: &str,
    prov: &fvoci_store::StoredProvider,
    late_dav_hash: &[u8; 32],
    late_pat_digest: &str,
) {
    let late_dav_id = new_id();
    sqlx::query(
        "INSERT INTO dav_tokens \
         (id, org_id, user_id, name, token_prefix, token_hash, scopes, access, \
          origin_provider_id, origin_provider_revision, origin_issuer, origin_subject, created_at) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, 'Late Cross-Org DAV', 'fvoci_dav_late01', $4, \
                 '[\"dav\"]'::jsonb, 'read_write', $5::uuid, $6, $7, 'sub-alice', \
                 TIMESTAMPTZ 'epoch' + $8 * INTERVAL '1 millisecond')",
    )
    .bind(&late_dav_id)
    .bind(org_id)
    .bind(alice)
    .bind(late_dav_hash.as_slice())
    .bind(&prov.id)
    .bind(prov.revision)
    .bind(&prov.issuer)
    .bind(T0 + 50)
    .execute(&mut *holder)
    .await
    .expect("insert cross-org dav token under held provider share lock");
    let late_pat_id = new_id();
    sqlx::query(
        "INSERT INTO api_tokens \
         (id, user_id, name, token_prefix, token_hash, scope, allow_personal_space, notify_self, \
          origin_provider_id, origin_provider_revision, origin_issuer, origin_subject, \
          created_at, expires_at) \
         VALUES ($1::uuid, $2::uuid, 'Late Cross-Org PAT', 'fvoci_pat_late01', $3, 'read', \
                 false, false, $4::uuid, $5, $6, 'sub-alice', \
                 TIMESTAMPTZ 'epoch' + $7 * INTERVAL '1 millisecond', \
                 TIMESTAMPTZ 'epoch' + $8 * INTERVAL '1 millisecond')",
    )
    .bind(&late_pat_id)
    .bind(alice)
    .bind(late_pat_digest)
    .bind(&prov.id)
    .bind(prov.revision)
    .bind(&prov.issuer)
    .bind(T0 + 50)
    .bind(T0 + 86_400_000)
    .execute(&mut *holder)
    .await
    .expect("insert cross-org api token under held provider share lock");
}

async fn assert_purge_blocks_on_provider_share_lock(test: &crate::common::TestStore, alice: &str) {
    let (org_lock, prov_lock, _sess_lock) = setup_disposable_sso_org(
        test,
        alice,
        "Lock Proof Org",
        "https://idp-lock.example",
        "r1-lock-dig",
        T0,
    )
    .await;
    let store_lock = test.for_org(&org_lock).expect("lock handle");
    assert!(
        matches!(
            store_lock
                .ask_org_deletion(alice, "Lock Proof Org", T0, T0 + 1_000)
                .await
                .expect("schedule"),
            OrgDeletionAsked::Scheduled(_)
        ),
        "org deletion must schedule before purge"
    );
    let mut holder = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "BEGIN; SELECT id FROM oidc_providers WHERE id = '{}' FOR SHARE",
        prov_lock.id
    )))
    .execute(&mut holder)
    .await
    .expect("hold provider for share");
    let purge_store = store_lock.clone();
    let purging = tokio::spawn(async move {
        purge_store
            .purge_organization(OrgPurger::Housekeeping, T0 + 2_000)
            .await
    });
    let mut blocked = false;
    for _ in 0..200 {
        if wait_for_lock(test).await {
            blocked = true;
            break;
        }
        if purging.is_finished() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        blocked,
        "purge_organization must block on FOR SHARE held against oidc_providers"
    );
    // Insert cross-org DAV and API tokens referencing `prov_lock.id` INSIDE the held
    // `FOR SHARE` tx while `purge_organization` is already blocked. If purge only blocked
    // on the cascade inside `DELETE FROM organizations` (after revocation already ran),
    // these newly-committed tokens would survive unrevoked; blocking up front on
    // `oidc_providers FOR UPDATE` guarantees READ COMMITTED revocation sees and revokes them.
    let late_dav_hash = [0xEE_u8; 32];
    let late_pat_digest = "r2-late-cross-org-pat-digest";
    insert_late_cross_org_tokens(
        &mut holder,
        &test.org_id,
        alice,
        &prov_lock,
        &late_dav_hash,
        late_pat_digest,
    )
    .await;
    sqlx::raw_sql("COMMIT")
        .execute(&mut holder)
        .await
        .expect("release share lock");
    assert!(
        purging.await.expect("join").expect("purge").is_some(),
        "org purge must complete once the provider FOR SHARE lock is released"
    );
    let late_dav = test
        .lookup_dav_token_by_hash(&late_dav_hash)
        .await
        .expect("lookup late dav token")
        .expect("late dav token row must exist");
    assert!(
        late_dav.revoked_at.is_some(),
        "cross-org DAV token committed while provider FOR SHARE was held must be revoked"
    );
    assert!(
        test.live_api_token(late_pat_digest, T0 + 100)
            .await
            .expect("lookup late api token")
            .is_none(),
        "cross-org API token committed while provider FOR SHARE was held must be revoked"
    );
}

/// Item 1 (c): Org A purge locks `oidc_providers` `FOR UPDATE` before session deletion and
/// token revocation, so concurrent cross-org DAV / API token issuance to org B can never
/// leave a live token after org A is purged.
#[tokio::test]
async fn concurrent_org_purge_and_cross_org_token_issuance_leaves_no_live_token() {
    let test = common::setup().await;
    let alice = admin(&test, "r1_race_alice").await;
    let ws_b = common::workspace_of(&test, &[&alice]).await;
    assert_purge_blocks_on_provider_share_lock(&test, &alice).await;

    for round in 0_u8..8 {
        let name = format!("Race Org {round}");
        let issuer = format!("https://idp-race-{round}.example");
        let dig = format!("r1-race-dig-{round}");
        let (org_a, _prov_a, sess_a) =
            setup_disposable_sso_org(&test, &alice, &name, &issuer, &dig, T0).await;
        let store_a = test.for_org(&org_a).expect("org_a");
        assert!(matches!(
            store_a
                .ask_org_deletion(&alice, &name, T0, T0 + 1_000)
                .await
                .expect("ask"),
            OrgDeletionAsked::Scheduled(_)
        ));

        let dav_hash = [0xE0_u8 + round; 32];
        let pat_digest = format!("r1-pat-digest-{round}");
        let pat_id = new_id();
        let granted = [GrantedWorkspace {
            workspace_id: &ws_b,
            org_id: &test.org_id,
        }];
        let pat_req = TokenToIssue {
            id: &pat_id,
            user_id: &alice,
            session_id: &sess_a,
            name: "Race PAT",
            token_prefix: "fvoci_pat_race01",
            token_digest: &pat_digest,
            scope: ApiTokenScope::Read,
            workspaces: &granted,
            allow_personal_space: false,
            notify_self: false,
            created_at: T0 + 50,
            expires_at: T0 + 86_400_000,
        };
        let (purged, dav_outcome, pat_outcome) = tokio::join!(
            store_a.purge_organization(OrgPurger::Housekeeping, T0 + 2_000),
            issue_dav_on(
                &test,
                DavIssue {
                    user_id: &alice,
                    session_id: &sess_a,
                    session_digest: &dig,
                    name: "Race DAV",
                    prefix: "fvoci_dav_race01",
                    hash: &dav_hash,
                    at: T0 + 50,
                },
            ),
            test.issue_api_token(&pat_req),
        );
        assert!(purged.expect("purge ok").is_some());
        match dav_outcome.expect("dav ok") {
            DavTokenIssuance::ProviderChanged | DavTokenIssuance::SessionEnded => {}
            DavTokenIssuance::Issued(_) => {
                let row = test
                    .lookup_dav_token_by_hash(&dav_hash)
                    .await
                    .expect("lookup")
                    .expect("row");
                assert!(
                    row.revoked_at.is_some(),
                    "round {round}: concurrent DAV token survived org A purge!"
                );
            }
            DavTokenIssuance::LimitReached { .. } => {
                panic!("round {round}: unexpected DAV issuance limit reached")
            }
        }
        match pat_outcome.expect("pat ok") {
            Issuance::ProviderChanged | Issuance::SessionEnded => {}
            Issuance::Issued(_) => {
                assert!(
                    test.live_api_token(&pat_digest, T0 + 100)
                        .await
                        .expect("pat lookup")
                        .is_none(),
                    "round {round}: concurrent API token survived org A purge!"
                );
            }
            Issuance::NoLongerWorksIn(_) | Issuance::TooMany => {
                panic!("round {round}: unexpected API token issuance rejection")
            }
        }
    }
    test.teardown().await;
}

//! Store-level regression tests for calendar-feed revocation (A1-6), DAV OIDC origin &
//! `IdP` revocation (B1-1), live DAV plan cap (B1-3), and crash-resumed personal-space
//! erasure auditing (B1-5).

use fvoci_model::dav::{DavTokenAccess, DavTokenScope, DavTokenScopes};
use fvoci_model::{
    Capability, EntitlementMode, LoginOrigin, PrivacyDestructionChannel, PrivacyDestructionKind,
    new_id,
};
use fvoci_store::dav::{DavTokenIssuance, NewDavTokenRow};
use fvoci_store::{
    CalendarFeedIssuance, Erasing, ErasureAudit, ErasureEnd, ErasureInitiator, Identity,
    NewCalendarFeedToken, OverPlan, RegisterQuery, Store, StoreError, Unlinked,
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
        "expected OverPlan(MaxApiTokensPerMember), got {over:?}"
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
        "{entry:?}"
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

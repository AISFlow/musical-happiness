//! Integration tests for exact microsecond keyset cursor pagination on
//! `Store::org_members` (with search `q`) and `Store::pending_org_deletions`.

use fvoci_model::org_deletion::PendingOrgDeletionCursor;
use fvoci_model::org_members::OrgMemberCursor;
use fvoci_model::{
    ApiTokenScope, MailKind, MailLane, MailOutcome, OrgRole, PersonName, PersonNameChange, Session,
    Tier, new_id,
};
use fvoci_store::{
    EDU_LINK_LIFETIME_MILLIS, EduConfirmOutcome, EduRequestOutcome, EduVerificationRequest,
    Erasing, ErasureEnd, ErasureStart, GrantedWorkspace, Issuance, MailClaim, MailPayload,
    MailRenewal, NewMail, OrgMembersFilter, TokenToIssue,
};

use crate::common;

async fn seed_cursor_members(test: &common::TestStore) -> (String, String, String, String) {
    let first = common::user(test, "member-first").await;
    let id_a = common::user(test, "member-a").await;
    let id_b = common::user(test, "member-b").await;
    let id_c = common::user(test, "member-c").await;
    let (smaller_id, larger_id) = if id_a < id_b {
        (id_a, id_b)
    } else {
        (id_b, id_a)
    };
    test.change_person_name(
        &larger_id,
        &PersonNameChange {
            first_name: Some("영환".to_owned()),
            last_name: Some("김".to_owned()),
            latin_first_name: Some("Younghwan".to_owned()),
            latin_last_name: Some("Kim".to_owned()),
            ..PersonNameChange::default()
        },
    )
    .await
    .expect("set structured person name");
    test.change_person_name(
        &id_c,
        &PersonNameChange {
            custom_name: Some("100%_lead".to_owned()),
            ..PersonNameChange::default()
        },
    )
    .await
    .expect("set wildcard custom name");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET email = 'private-addr-only@example.test' WHERE id = '{larger_id}'"
        ))
        .await
        .expect("set user email");

    // larger_id is 1 us earlier than smaller_id within the same ms; id_c ties smaller_id.
    for (uid, ts) in [
        (&first, "2026-06-01 00:00:00.000000+00"),
        (&larger_id, "2026-06-01 00:00:00.123456+00"),
        (&smaller_id, "2026-06-01 00:00:00.123457+00"),
        (&id_c, "2026-06-01 00:00:00.123457+00"),
    ] {
        test.execute_unchecked(&format!(
            "UPDATE organization_members SET created_at = '{ts}'::timestamptz \
             WHERE org_id = '{}' AND user_id = '{uid}'",
            test.org_id
        ))
        .await
        .expect("set microsecond created_at");
    }
    (first, larger_id, smaller_id, id_c)
}

#[tokio::test]
async fn org_members_cursor_pagination_handles_sub_millisecond_timestamps_and_search() {
    let test = common::setup().await;
    let (first, larger_id, smaller_id, id_c) = seed_cursor_members(&test).await;

    let mut expected_tail = [smaller_id.clone(), id_c.clone()];
    expected_tail.sort();
    let expected = vec![
        first.clone(),
        larger_id.clone(),
        expected_tail[0].clone(),
        expected_tail[1].clone(),
    ];

    // Page one member at a time across the entire org.
    let mut collected = Vec::new();
    let mut cursor: Option<OrgMemberCursor> = None;
    loop {
        let page = test
            .org_members(&OrgMembersFilter {
                cursor: cursor.as_ref(),
                q: None,
                limit: 1,
            })
            .await
            .expect("page members");
        assert!(page.members.len() <= 1, "limit=1 returns at most 1 row");
        collected.extend(page.members.into_iter().map(|m| m.user_id));
        match page.next_cursor {
            Some(next) => {
                cursor = Some(next.parse().expect("valid cursor"));
            }
            None => break,
        }
    }
    assert_eq!(
        collected, expected,
        "exact microsecond order with zero skips/dupes"
    );

    // Search matches structured Korean name, Latin name (both orders), and literal `%_`, never email.
    for (query, want_id) in [
        ("김영환", Some(larger_id.as_str())),
        ("김 영환", Some(larger_id.as_str())),
        ("YOUNGHWAN", Some(larger_id.as_str())),
        ("Kim Younghwan", Some(larger_id.as_str())),
        ("Younghwan Kim", Some(larger_id.as_str())),
        ("100%_", Some(id_c.as_str())),
        ("private-addr-only", None),
        ("%lead", None),
    ] {
        let page = test
            .org_members(&OrgMembersFilter {
                cursor: None,
                q: Some(query),
                limit: 50,
            })
            .await
            .expect("search members");
        let got: Vec<&str> = page.members.iter().map(|m| m.user_id.as_str()).collect();
        let expected_ids: Vec<&str> = want_id.into_iter().collect();
        assert_eq!(got, expected_ids, "search q={query:?}");
        assert_eq!(page.next_cursor, None, "single page for q={query:?}");
    }

    // Sanity check PersonName is decoded intact after shifting column offset for created_at.
    let kim = test
        .org_members(&OrgMembersFilter {
            cursor: None,
            q: Some("김영환"),
            limit: 10,
        })
        .await
        .expect("search kim");
    assert_eq!(
        kim.members[0].name,
        PersonName {
            first_name: "영환".to_owned(),
            last_name: "김".to_owned(),
            latin_first_name: "Younghwan".to_owned(),
            latin_last_name: "Kim".to_owned(),
            ..PersonName::default()
        },
        "PersonName columns decoded at shifted offset"
    );
}

#[tokio::test]
async fn pending_org_deletions_orders_by_purge_after_micros_and_excludes_non_pending() {
    let test = common::setup().await;
    let admin = common::user(&test, "org-owner").await;

    let make_org = |name: &'static str| {
        let store = test.store.clone();
        let admin = admin.clone();
        async move {
            let (org_id, _) = common::organization(&store, name).await;
            store
                .for_org(&org_id)
                .expect("org scope")
                .add_organization_member(&admin, OrgRole::Admin)
                .await
                .expect("add admin");
            org_id
        }
    };

    let org_a = make_org("Pending A").await;
    let org_b = make_org("Pending B").await;
    let org_live = make_org("Still Live").await;
    let org_cancelled = make_org("Cancelled").await;

    let (smaller_org, larger_org) = if org_a < org_b {
        (org_a, org_b)
    } else {
        (org_b, org_a)
    };

    let now = 1_765_584_000_000_i64;
    let purge = now + 30 * 86_400_000;
    for oid in [&larger_org, &smaller_org, &org_cancelled] {
        let org_store = test.for_org(oid).expect("org scope");
        let org = org_store.organization().await.expect("org");
        org_store
            .ask_org_deletion(&admin, &org.name, now, purge)
            .await
            .expect("schedule deletion");
    }
    test.for_org(&org_cancelled)
        .expect("cancelled scope")
        .cancel_org_deletion(&admin, now + 1000)
        .await
        .expect("cancel deletion");

    // Set purge_after 1 microsecond apart with larger UUID earlier in time.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET purge_after = '2026-07-01 00:00:00.500001+00'::timestamptz \
             WHERE id = '{larger_org}'"
        ))
        .await
        .expect("set earlier purge_after");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organizations SET purge_after = '2026-07-01 00:00:00.500002+00'::timestamptz \
             WHERE id = '{smaller_org}'"
        ))
        .await
        .expect("set later purge_after");

    let mut seen = Vec::new();
    let mut cursor: Option<PendingOrgDeletionCursor> = None;
    loop {
        let page = test
            .pending_org_deletions(cursor.as_ref(), 1)
            .await
            .expect("list pending deletions");
        assert!(page.entries.len() <= 1, "limit=1 returns at most 1 row");
        for entry in page.entries {
            assert_eq!(
                entry.requested_by.as_deref(),
                Some(admin.as_str()),
                "requested_by matches admin"
            );
            assert_eq!(entry.requested_at, now, "requested_at matches");
            seen.push(entry.org_id);
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next.parse().expect("valid cursor")),
            None => break,
        }
    }

    assert_eq!(
        seen,
        vec![larger_org, smaller_org],
        "exact microsecond purge_after order; live ({org_live}) and cancelled ({org_cancelled}) excluded"
    );
}

#[tokio::test]
async fn pending_org_deletions_omits_erased_requester_id() {
    let test = common::setup().await;
    let keeper = common::user(&test, "keeper-admin").await;
    let requester = common::user(&test, "erased-requester").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE org_id = '{}' AND user_id = '{keeper}'",
            test.org_id
        ))
        .await
        .expect("promote keeper");

    let (target_org, _) = common::organization(&test.store, "Scheduled Then Erased").await;
    let target_store = test.for_org(&target_org).expect("target org scope");
    target_store
        .add_organization_member(&requester, OrgRole::Admin)
        .await
        .expect("add requester");
    let now = 1_765_584_000_000_i64;
    let purge = now + 30 * 86_400_000;
    target_store
        .ask_org_deletion(&requester, "Scheduled Then Erased", now, purge)
        .await
        .expect("schedule org deletion");

    assert!(
        matches!(
            test.begin_account_erasure(&requester, now + 1, Erasing::AtOnce)
                .await
                .expect("begin erasure"),
            ErasureStart::Begun(_)
        ),
        "requester erasure begins"
    );
    let orgs = test
        .organizations_of_account(&requester)
        .await
        .expect("list requester orgs");
    for oid in orgs {
        test.for_org(&oid)
            .expect("org handle")
            .erase_account_from_organization(&requester, Erasing::AtOnce)
            .await
            .expect("erase requester from org");
    }
    assert_eq!(
        test.finish_account_erasure(&requester, now + 2)
            .await
            .expect("finish erasure"),
        ErasureEnd::Erased,
        "requester account erased"
    );

    let page = test
        .pending_org_deletions(None, 50)
        .await
        .expect("list pending deletions");
    let entry = page
        .entries
        .iter()
        .find(|e| e.org_id == target_org)
        .expect("scheduled org remains pending after requester erasure");
    assert_eq!(
        entry.requested_by, None,
        "erased requester account ID must not leak via requestedBy"
    );
}

async fn queue_and_send_edu_link(
    test: &common::TestStore,
    fence: &fvoci_store::ServerFence,
    admin: &str,
    now: i64,
    digest_token: &str,
) {
    let digest = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    let payload = MailPayload::new(r#"{"language":"en"}"#.to_owned());
    let outcome = test
        .request_edu_verification(EduVerificationRequest {
            org_id: &test.org_id,
            user_id: admin,
            address_digest: digest,
            max_orgs: 2,
            now,
            mail: NewMail {
                id: &new_id(),
                kind: MailKind::EduVerification,
                recipient: "prof@snu.ac.kr",
                user_id: Some(admin),
                org_id: Some(&test.org_id),
                payload: &payload,
                now,
            },
        })
        .await
        .expect("queue edu request");
    assert_eq!(outcome, EduRequestOutcome::Queued, "request queued");
    assert!(
        test.has_pending_edu_request(now).await.expect("pending"),
        "queued mail counts as pending before send"
    );
    assert!(
        test.org_plan_with_edu(now)
            .await
            .expect("snapshot queued")
            .has_pending_edu_request,
        "snapshot reports pending while mail queued"
    );

    let claimed = test
        .claim_mail(
            fence,
            &MailClaim {
                now,
                lease_until: now + 60_000,
                lanes: &MailLane::ALL,
                passing_orgs: &[],
                passing: &[],
            },
        )
        .await
        .expect("claim")
        .expect("edu mail");
    assert!(
        matches!(
            test.renew_edu_verification_link_for(fence, &claimed, digest_token, now)
                .await
                .expect("renew"),
            MailRenewal::Renewed(_)
        ),
        "link renewed"
    );
    assert!(
        test.finish_mail(&claimed, MailOutcome::Sent, None, now)
            .await
            .expect("finish mail"),
        "mail marked sent"
    );
}

#[tokio::test]
async fn edu_pending_snapshot_tracks_queued_live_expired_and_demoted_states() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = common::user(&test, "edu-admin").await;
    let backup = common::user(&test, "edu-backup").await;
    for uid in [&admin, &backup] {
        test.system()
            .execute_unchecked(&format!(
                "UPDATE organization_members SET role = 'admin' WHERE org_id = '{}' AND user_id = '{uid}'",
                test.org_id
            ))
            .await
            .expect("promote admin");
        test.system()
            .execute_unchecked(&format!(
                "UPDATE users SET email_verified_at = now(), is_admin = true WHERE id = '{uid}'"
            ))
            .await
            .expect("mark verified instance admin");
    }

    let t0 = 1_765_584_000_000_i64;
    let initial = test.org_plan_with_edu(t0).await.expect("initial snapshot");
    assert_eq!(initial.plan.tier, Tier::Free, "starts on FREE");
    assert_eq!(initial.edu_verified_at, None, "not verified");
    assert!(!initial.has_pending_edu_request, "not pending");

    queue_and_send_edu_link(&test, &fence, &admin, t0, "edu-tok-digest").await;

    assert!(
        test.has_pending_edu_request(t0 + 3_600_000)
            .await
            .expect("live link"),
        "live 24h link is pending"
    );
    let after_25h = t0 + EDU_LINK_LIFETIME_MILLIS + 3_600_000;
    assert!(
        !test
            .has_pending_edu_request(after_25h)
            .await
            .expect("expired link"),
        "expired 25h link is no longer pending"
    );
    assert!(
        !test
            .org_plan_with_edu(after_25h)
            .await
            .expect("snapshot expired")
            .has_pending_edu_request,
        "snapshot reports not pending after 24h link expiry"
    );

    // Demoted requester is no longer pending even while the link is live.
    test.set_org_role(&admin, OrgRole::Member, &backup)
        .await
        .expect("demote requester");
    assert!(
        !test
            .has_pending_edu_request(t0 + 3_600_000)
            .await
            .expect("demoted requester"),
        "demoted admin request is no longer pending"
    );

    // Re-promote and complete -> single snapshot sees EDU + verified_at + !pending.
    test.set_org_role(&admin, OrgRole::Admin, &backup)
        .await
        .expect("re-promote requester");
    assert_eq!(
        test.complete_edu_verification("edu-tok-digest", 2, t0 + 7_200_000)
            .await
            .expect("complete edu"),
        EduConfirmOutcome::Upgraded {
            org_id: test.org_id.clone()
        },
        "edu verification completes"
    );
    let verified = test
        .org_plan_with_edu(t0 + 7_200_000)
        .await
        .expect("verified snapshot");
    assert_eq!(verified.plan.tier, Tier::Edu, "snapshot tier is EDU");
    assert_eq!(
        verified.edu_verified_at,
        Some(t0 + 7_200_000),
        "snapshot has verified_at"
    );
    assert!(
        !verified.has_pending_edu_request,
        "verified org has no pending request"
    );
}

async fn queue_and_renew_edu_mail(
    test: &common::TestStore,
    fence: &fvoci_store::ServerFence,
    admin: &str,
    now: i64,
    digest_token: &str,
) -> fvoci_store::ClaimedMail {
    let digest = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let payload = MailPayload::new(r#"{"language":"en"}"#.to_owned());
    let outcome = test
        .request_edu_verification(EduVerificationRequest {
            org_id: &test.org_id,
            user_id: admin,
            address_digest: digest,
            max_orgs: 2,
            now,
            mail: NewMail {
                id: &new_id(),
                kind: MailKind::EduVerification,
                recipient: "faculty@snu.ac.kr",
                user_id: Some(admin),
                org_id: Some(&test.org_id),
                payload: &payload,
                now,
            },
        })
        .await
        .expect("queue edu request");
    assert_eq!(outcome, EduRequestOutcome::Queued, "request queued");
    let claimed = test
        .claim_mail(
            fence,
            &MailClaim {
                now,
                lease_until: now + 60_000,
                lanes: &MailLane::ALL,
                passing_orgs: &[],
                passing: &[],
            },
        )
        .await
        .expect("claim")
        .expect("edu mail");
    assert!(
        matches!(
            test.renew_edu_verification_link_for(fence, &claimed, digest_token, now)
                .await
                .expect("renew"),
            MailRenewal::Renewed(_)
        ),
        "link renewed"
    );
    claimed
}

#[tokio::test]
async fn edu_pending_excludes_failed_mail_delivery_and_keeps_null_open_and_sent() {
    let test = common::setup().await;
    let (_lock, fence) = crate::mail_outbox::server_lock(&test).await;
    let admin = common::user(&test, "edu-mail-admin").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE organization_members SET role = 'admin' WHERE org_id = '{}' AND user_id = '{admin}'",
            test.org_id
        ))
        .await
        .expect("promote admin");
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET email_verified_at = now() WHERE id = '{admin}'"
        ))
        .await
        .expect("verify admin email");

    let t0 = 1_765_584_000_000_i64;
    for (idx, failed_outcome) in [
        MailOutcome::Refused,
        MailOutcome::Suppressed,
        MailOutcome::GivenUp,
    ]
    .into_iter()
    .enumerate()
    {
        let now = t0 + i64::try_from(idx).expect("small idx") * 10_000;
        let claimed =
            queue_and_renew_edu_mail(&test, &fence, &admin, now, &format!("fail-tok-{idx}")).await;
        assert!(
            test.has_pending_edu_request(now + 1)
                .await
                .expect("open mail pending"),
            "open mail with unexpired token is pending ({failed_outcome:?})"
        );
        assert!(
            test.finish_mail(&claimed, failed_outcome, None, now + 2)
                .await
                .expect("finish failed mail"),
            "mail marked {failed_outcome:?}"
        );
        assert!(
            !test
                .has_pending_edu_request(now + 3)
                .await
                .expect("failed mail not pending"),
            "failed mail ({failed_outcome:?}) excludes unexpired token from pending"
        );
        assert!(
            !test
                .org_plan_with_edu(now + 3)
                .await
                .expect("snapshot failed mail")
                .has_pending_edu_request,
            "snapshot excludes failed mail ({failed_outcome:?}) from pending"
        );
    }

    // Delivered mail (`sent`) keeps unexpired token pending.
    let t_sent = t0 + 100_000;
    let sent_mail = queue_and_renew_edu_mail(&test, &fence, &admin, t_sent, "sent-tok").await;
    assert!(
        test.finish_mail(&sent_mail, MailOutcome::Sent, None, t_sent + 1)
            .await
            .expect("finish sent mail"),
        "mail marked sent"
    );
    assert!(
        test.has_pending_edu_request(t_sent + 2)
            .await
            .expect("sent pending"),
        "sent mail with unexpired token stays pending"
    );
    assert!(
        test.org_plan_with_edu(t_sent + 2)
            .await
            .expect("snapshot sent")
            .has_pending_edu_request,
        "snapshot reports pending for sent mail"
    );

    // Unexpired token with `token_mail_id IS NULL` stays pending.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE edu_verification_requests SET token_mail_id = NULL WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("clear token_mail_id");
    assert!(
        test.has_pending_edu_request(t_sent + 3)
            .await
            .expect("null mail id pending"),
        "unexpired token with NULL token_mail_id stays pending"
    );
}

#[tokio::test]
async fn api_tokens_of_organization_returns_owner_identity_and_hides_erased_owner() {
    let test = common::setup().await;
    let owner = common::user(&test, "token-owner").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET display_name = 'Token Owner Name' WHERE id = '{owner}'"
        ))
        .await
        .expect("set display name");

    let now = 1_765_584_000_000_i64;
    let session = Session {
        id: new_id(),
        user_id: owner.clone(),
        created_at: now,
        last_used_at: now,
        expires_at: now + 86_400_000,
        ..Session::default()
    };
    assert!(
        test.create_session(&session, &new_id(), "")
            .await
            .expect("create session"),
        "session stored"
    );
    let token_id = new_id();
    let granted = [GrantedWorkspace {
        workspace_id: &test.workspace_id,
        org_id: &test.org_id,
    }];
    let issued = test
        .issue_api_token(&TokenToIssue {
            id: &token_id,
            user_id: &owner,
            session_id: &session.id,
            name: "Page Two Bot",
            token_prefix: "fvoci_pat_123456",
            token_digest: "1111111111111111111111111111111111111111111111111111111111111111",
            scope: ApiTokenScope::Read,
            workspaces: &granted,
            allow_personal_space: false,
            notify_self: false,
            created_at: now,
            expires_at: now + 86_400_000,
        })
        .await
        .expect("issue token");
    assert!(matches!(issued, Issuance::Issued(_)), "token issued");

    let listed = test
        .api_tokens_of_organization(now + 1)
        .await
        .expect("list");
    assert_eq!(listed.len(), 1, "one token listed");
    assert_eq!(
        listed[0].owner_username.as_deref(),
        Some("token-owner"),
        "username"
    );
    assert_eq!(
        listed[0].owner_display_name.as_deref(),
        Some("Token Owner Name"),
        "display name"
    );

    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = now(), erase_started_at = now(), erased_at = now() \
             WHERE id = '{owner}'"
        ))
        .await
        .expect("mark owner erased");
    let after = test
        .api_tokens_of_organization(now + 1)
        .await
        .expect("after erase");
    assert_eq!(after.len(), 1, "token row still returned");
    assert_eq!(
        after[0].owner_username, None,
        "erased owner username hidden"
    );
    assert_eq!(
        after[0].owner_display_name, None,
        "erased owner display name hidden"
    );
}

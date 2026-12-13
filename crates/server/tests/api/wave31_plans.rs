//! Wave 31 (A4 + W3) API integration tests:
//! - Server-owned plan quote endpoints (`POST /org/{orgId}/plan-quote` and
//!   `POST /operator/plan-quote`) and per-tier `supportsPerSeat` / `allowsAlphaEarlyAdopter` flags
//! - Server-owned `OrgUsage.meters[]` (with `form_grace` regression) and `OrgUsage.eduStatus`
//! - Cursor + search (`q`) pagination on `GET /org/{orgId}/members` with exact microsecond keys
//! - Operator pending org deletions list (`GET /operator/organizations/pending-deletions`)

use std::time::Duration;

use fvoci_model::entitlements::{EduStatus, MeterState, PlanQuote};
use fvoci_model::org_deletion::PendingOrgDeletionPage;
use fvoci_model::org_members::OrgMembersPage;
use fvoci_model::{BillingMode, Capability, OrgRole, OrgUsage, UserWorkspace, Workspace, new_id};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer};
use crate::fake_smtp::FakeSmtp;
use crate::oidc::org_of;
use crate::passkeys::with_password_step_up;
use crate::plans::{grant, on as plans_on, operator};

const GIB: u64 = 1024 * 1024 * 1024;

async fn verify_email(ts: &TestServer, user_id: &str) {
    ts.app
        .store()
        .system()
        .execute_unchecked(&format!(
            "UPDATE users SET email_verified_at = now() WHERE id = '{user_id}'"
        ))
        .await
        .expect("mark user email verified");
}

async fn wait_for_edu_token(smtp: &FakeSmtp, recipient: &str) -> String {
    let body =
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if let Some(msg) = smtp.messages().await.into_iter().find(|m| {
                    m.recipient == recipient && m.decoded.contains("/confirm-email?edu=1#")
                }) {
                    return msg.decoded;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("EDU verification email arrives");
    let link = body
        .lines()
        .find(|line| line.starts_with("http") && line.contains("/confirm-email?edu=1#"))
        .expect("EDU link line");
    link.split_once('#').expect("fragment").1.trim().to_owned()
}

async fn issue_pat(client: &Client, workspace_id: &str) -> String {
    let resp: Value = client
        .post(
            "/users/me/api-tokens",
            &json!({
                "name": "wave31-pat",
                "scope": "write",
                "workspaceIds": [workspace_id],
            }),
        )
        .await
        .created_json();
    resp["token"].as_str().expect("pat secret").to_owned()
}

async fn assert_quote_endpoint(client: &Client, path: &str) {
    let per_seat: PlanQuote = client
        .post(
            path,
            &json!({"tier": "team", "billingMode": "per_seat", "seats": 3}),
        )
        .await
        .ok_json();
    assert_eq!(per_seat.billing_mode, BillingMode::PerSeat, "{path}");
    assert_eq!(per_seat.licensed_seats, Some(3), "{path}");
    assert!(!per_seat.snapped_to_flat, "{path} should not snap at 3");
    assert_eq!(per_seat.break_even_seats, Some(5), "{path}");
    assert_eq!(per_seat.entitlements.max_members, Some(3), "{path}");
    assert_eq!(
        per_seat.entitlements.max_storage_bytes,
        Some(150 * GIB),
        "{path}"
    );
    assert_eq!(
        per_seat.entitlements.form_submissions_per_month,
        Some(7_500),
        "{path}"
    );
    assert_eq!(
        per_seat.entitlements.workspace_mail_per_month,
        Some(7_500),
        "{path}"
    );

    let snapped: PlanQuote = client
        .post(
            path,
            &json!({"tier": "team", "billingMode": "per_seat", "seats": 5}),
        )
        .await
        .ok_json();
    assert_eq!(snapped.billing_mode, BillingMode::Flat, "{path}");
    assert_eq!(snapped.licensed_seats, None, "{path}");
    assert!(snapped.snapped_to_flat, "{path} should snap at 5");
    assert_eq!(snapped.break_even_seats, Some(5), "{path}");
    assert_eq!(snapped.entitlements.max_members, None, "{path}");
    assert_eq!(
        snapped.entitlements.max_storage_bytes,
        Some(300 * GIB),
        "server storage ceiling bounds quote"
    );

    for (body, pointer) in [
        (
            json!({"tier": "free", "billingMode": "per_seat", "seats": 2}),
            "/billingMode",
        ),
        (
            json!({"tier": "team", "billingMode": "per_seat", "seats": 0}),
            "/seats",
        ),
        (
            json!({"tier": "team", "billingMode": "flat", "seats": 2}),
            "/seats",
        ),
    ] {
        let resp = client.post(path, &body).await;
        resp.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(resp.value()["errors"][0]["pointer"], pointer, "{path}");
    }
}

#[tokio::test]
async fn plan_quote_endpoints_normalize_auto_snap_ceilings_and_flags() {
    let ts = Setup::local_mode()
        .configure(|cfg| {
            plans_on(cfg);
            // Set server storage ceiling below Team flat (500 GiB) to prove ceilings cap quotes.
            cfg.max_org_storage_bytes = 300 * GIB;
        })
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let admin_name = ts.client.me().await.username;
    let unstepped = ts.login(&admin_name, PASSWORD).await;
    let op = operator(&ts, &ts.client).await;

    // 1. Both OrgUsage.tiers and OperatorOrgEntitlements.tiers carry per-tier flags.
    let usage: OrgUsage = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    let op_view: Value = op
        .get(&format!("/operator/orgs/{org_id}/entitlements"))
        .await
        .ok_json();
    assert_eq!(usage.tiers.len(), 6, "six tiers in usage catalog");
    for row in &usage.tiers {
        let expected = matches!(row.tier.as_str(), "edu_pro" | "team" | "team_pro");
        assert_eq!(
            row.supports_per_seat, expected,
            "usage supportsPerSeat {}",
            row.tier
        );
        assert_eq!(
            row.allows_alpha_early_adopter, expected,
            "usage allowsAlphaEarlyAdopter {}",
            row.tier
        );
    }
    let op_tiers = op_view["tiers"].as_array().expect("operator tiers");
    assert_eq!(op_tiers.len(), 6, "six tiers in operator catalog");
    for row in op_tiers {
        let tier = row["tier"].as_str().expect("tier");
        let expected = matches!(tier, "edu_pro" | "team" | "team_pro");
        assert_eq!(
            row["supportsPerSeat"], expected,
            "op supportsPerSeat {tier}"
        );
        assert_eq!(
            row["allowsAlphaEarlyAdopter"], expected,
            "op allowsAlphaEarlyAdopter {tier}"
        );
    }

    // 2. Org-admin and operator quote endpoints agree on per-seat scaling, auto-snap, and ceilings.
    assert_quote_endpoint(&op, &format!("/org/{org_id}/plan-quote")).await;
    assert_quote_endpoint(&op, "/operator/plan-quote").await;

    // 3. Authorization boundaries: plain org member gets 404 on org quote & 403 on operator quote;
    //    un-stepped-up admin gets 403 on operator quote; PAT gets 403 on both.
    ts.client2
        .post(
            &format!("/org/{org_id}/plan-quote"),
            &json!({"tier": "team", "billingMode": "flat"}),
        )
        .await
        .check_not_found();
    ts.client2
        .post(
            "/operator/plan-quote",
            &json!({"tier": "team", "billingMode": "flat"}),
        )
        .await
        .check_status(StatusCode::FORBIDDEN);
    unstepped
        .post(
            "/operator/plan-quote",
            &json!({"tier": "team", "billingMode": "flat"}),
        )
        .await
        .check_status(StatusCode::FORBIDDEN);

    let pat = issue_pat(&op, ROOT_WORKSPACE_ID).await;
    let pat_client = ts.client_with_token(&pat);
    for path in [
        format!("/org/{org_id}/plan-quote"),
        "/operator/plan-quote".to_owned(),
    ] {
        let resp = pat_client
            .post(&path, &json!({"tier": "team", "billingMode": "flat"}))
            .await;
        resp.check_status(StatusCode::FORBIDDEN);
        assert_eq!(
            resp.error_reason(),
            "token_forbidden_endpoint",
            "PAT forbidden on {path}"
        );
    }

    ts.teardown().await;
}

async fn assert_form_grace_meters(ts: &TestServer, org_id: &str, period: &str) {
    // FREE forms cap is 200 with form_grace(200) = 20 (hard cap = 220).
    // Usage inside grace (200, 210) MUST report state Near, NOT Over.
    for (count, expected_state, expected_pct) in [
        (159_i64, MeterState::Ok, 80_u8),
        (160, MeterState::Near, 80),
        (200, MeterState::Near, 100),
        (210, MeterState::Near, 100),
        (220, MeterState::Over, 100),
        (221, MeterState::Blocked, 100),
    ] {
        ts.app
            .store()
            .system()
            .execute_unchecked(&format!(
                "INSERT INTO org_usage (org_id, period_ym, form_submissions, workspace_mail) \
                 VALUES ('{org_id}', '{period}', {count}, 0) \
                 ON CONFLICT (org_id, period_ym) DO UPDATE SET form_submissions = EXCLUDED.form_submissions"
            ))
            .await
            .expect("seed form_submissions count");
        let usage: OrgUsage = ts
            .client
            .get(&format!("/org/{org_id}/usage"))
            .await
            .ok_json();
        let forms = usage
            .meters
            .iter()
            .find(|m| m.capability == Capability::FormSubmissionsPerMonth)
            .expect("forms meter");
        assert_eq!(
            forms.used,
            u64::try_from(count).expect("non-negative count"),
            "forms.used for count={count}"
        );
        assert_eq!(forms.limit, Some(200), "FREE forms cap");
        assert_eq!(forms.percent, Some(expected_pct), "count={count}");
        assert_eq!(
            forms.state, expected_state,
            "forms meter state for count={count} (cap=200, grace=20)"
        );
    }
}

#[tokio::test]
async fn org_usage_meters_respect_form_grace_and_edu_status_transitions() {
    let smtp = FakeSmtp::start_on(0).await;
    let ts = Setup::native()
        .smtp(smtp.settings())
        .configure(plans_on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let admin = ts.client.me().await;
    verify_email(&ts, &admin.id).await;

    // 1. Initial FREE org: eduStatus is requestable, 4 meters present.
    let initial: OrgUsage = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(
        initial.edu_status,
        EduStatus::Requestable,
        "initial FREE eduStatus"
    );
    assert_eq!(initial.meters.len(), 4, "four metered capabilities");

    // 2. Regression: forms meter respects form_grace.
    assert_form_grace_meters(&ts, &org_id, &initial.period).await;

    // 3. Request EDU verification -> eduStatus becomes Pending.
    ts.client
        .post(
            &format!("/org/{org_id}/edu-verification"),
            &json!({"email": "researcher@snu.ac.kr"}),
        )
        .await
        .check_no_content();
    let pending: OrgUsage = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(
        pending.edu_status,
        EduStatus::Pending,
        "pending after request"
    );

    // 4. Confirm EDU verification -> eduStatus becomes Verified.
    let token = wait_for_edu_token(&smtp, "researcher@snu.ac.kr").await;
    ts.anonymous()
        .post("/edu-verification/complete", &json!({"token": token}))
        .await
        .check_no_content();
    let verified: OrgUsage = ts
        .client
        .get(&format!("/org/{org_id}/usage"))
        .await
        .ok_json();
    assert_eq!(verified.tier.as_str(), "edu", "upgraded to edu");
    assert_eq!(verified.edu_status, EduStatus::Verified, "verified status");
    assert!(
        verified.edu_verified_at.is_some(),
        "verified timestamp recorded"
    );

    // 5. Upgrade to TEAM -> eduStatus becomes None.
    let op = operator(&ts, &ts.client).await;
    grant(
        &op,
        &org_id,
        &json!({"tier": "team", "billingMode": "flat", "reason": "upgrade"}),
    )
    .await
    .check_ok();
    let upgraded: OrgUsage = op.get(&format!("/org/{org_id}/usage")).await.ok_json();
    assert_eq!(
        upgraded.edu_status,
        EduStatus::None,
        "TEAM eduStatus is none"
    );

    ts.teardown().await;
    smtp.stop().await;
}

#[tokio::test]
async fn org_members_cursor_pagination_search_and_validation() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let u1 = ts.client.me().await.id;
    let u2 = ts.client2.me().await.id;

    // Add a third member with a distinct structured name and wildcard custom name.
    let u3_client = ts
        .register_and_login("member3", "secret-three@example.test", PASSWORD)
        .await;
    let u3 = u3_client.me().await.id;
    u3_client
        .patch(
            "/users/me",
            &json!({
                "firstName": "지민",
                "lastName": "박",
                "latinFirstName": "Jimin",
                "latinLastName": "Park",
                "customName": "50%_team"
            }),
        )
        .await
        .check_ok();

    // Place two members 1 us apart with reversed UUID order so ms truncation would fail.
    let (smaller, larger) = if u2 < u3 {
        (u2.clone(), u3.clone())
    } else {
        (u3.clone(), u2.clone())
    };
    for (uid, ts_sql) in [
        (&u1, "2026-06-01 00:00:00.000000+00"),
        (&larger, "2026-06-01 00:00:00.222221+00"),
        (&smaller, "2026-06-01 00:00:00.222222+00"),
    ] {
        ts.app
            .store()
            .system()
            .execute_unchecked(&format!(
                "UPDATE organization_members SET created_at = '{ts_sql}'::timestamptz \
                 WHERE org_id = '{org_id}' AND user_id = '{uid}'"
            ))
            .await
            .expect("set member created_at");
    }

    // Walk cursor pages of size 1.
    let mut ids = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(c) => format!("/org/{org_id}/members?perPage=1&cursor={c}"),
            None => format!("/org/{org_id}/members?perPage=1"),
        };
        let page: OrgMembersPage = ts.client.get(&url).await.ok_json();
        assert!(page.members.len() <= 1, "perPage=1 cap");
        ids.extend(page.members.into_iter().map(|m| m.user_id));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(ids, vec![u1, larger, smaller], "microsecond cursor order");

    // Search matches structured Korean/Latin names and literal `%_`, never email.
    for (q, expected) in [
        ("박지민", vec![u3.as_str()]),
        ("jimin", vec![u3.as_str()]),
        ("50%25_", vec![u3.as_str()]),
        ("secret-three", vec![]),
    ] {
        let page: OrgMembersPage = ts
            .client
            .get(&format!("/org/{org_id}/members?q={q}"))
            .await
            .ok_json();
        let got: Vec<&str> = page.members.iter().map(|m| m.user_id.as_str()).collect();
        assert_eq!(got, expected, "q={q}");
    }

    // Parameter validation.
    let too_long_q = "a".repeat(201);
    for (query, param) in [
        ("perPage=0", "perPage"),
        ("perPage=1001", "perPage"),
        ("cursor=not-a-cursor", "cursor"),
        ("page=0", "page"),
    ] {
        let resp = ts
            .client
            .get(&format!("/org/{org_id}/members?{query}"))
            .await;
        resp.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(resp.value()["errors"][0]["parameter"], param, "{query}");
    }
    let long_resp = ts
        .client
        .get(&format!("/org/{org_id}/members?q={too_long_q}"))
        .await;
    long_resp.check_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        long_resp.value()["errors"][0]["parameter"],
        "q",
        "overlong q rejected"
    );

    ts.teardown().await;
}

async fn seed_pending_org_deletions(
    ts: &TestServer,
    op: &Client,
    admin_id: &str,
) -> (String, String, String) {
    let make_org = |name: &'static str| async move {
        let ws: UserWorkspace = op.post("/org", &json!({"name": name})).await.created_json();
        ws.org_id
    };
    let org_a = make_org("Delete Alpha").await;
    let org_b = make_org("Delete Beta").await;
    // Create the 3rd org via the store so `op` stays within the 3-org-per-account limit.
    let ws = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let org_cancelled = ts
        .app
        .store()
        .create_organization("Cancel Me", &ws)
        .await
        .expect("create cancelled org");
    ts.app
        .store()
        .for_org(&org_cancelled)
        .expect("cancelled org scope")
        .add_organization_member(admin_id, OrgRole::Admin)
        .await
        .expect("add admin to cancelled org");

    for (oid, name) in [
        (&org_a, "Delete Alpha"),
        (&org_b, "Delete Beta"),
        (&org_cancelled, "Cancel Me"),
    ] {
        op.post(
            &format!("/org/{oid}/deletion"),
            &json!({"organizationName": name}),
        )
        .await
        .check_ok();
    }
    op.delete(&format!("/users/me/organization-deletions/{org_cancelled}"))
        .await
        .check_no_content();

    let (smaller, larger) = if org_a < org_b {
        (org_a, org_b)
    } else {
        (org_b, org_a)
    };
    // Place larger UUID 1 microsecond earlier than smaller UUID.
    for (oid, ts_sql) in [
        (&larger, "2026-08-01 00:00:00.111111+00"),
        (&smaller, "2026-08-01 00:00:00.111112+00"),
    ] {
        ts.app
            .store()
            .system()
            .execute_unchecked(&format!(
                "UPDATE organizations SET purge_after = '{ts_sql}'::timestamptz WHERE id = '{oid}'"
            ))
            .await
            .expect("set purge_after");
    }
    (larger, smaller, org_cancelled)
}

#[tokio::test]
async fn operator_list_pending_org_deletions_pages_and_enforces_auth() {
    let ts = Setup::local_mode()
        .configure(|cfg| "open".clone_into(&mut cfg.org_creation))
        .start()
        .await
        .init_basic()
        .await;
    let org_live = org_of(&ts).await;
    let admin = ts.client.me().await;
    let unstepped = ts.login(&admin.username, PASSWORD).await;
    let op = with_password_step_up(&ts, &ts.client).await;
    let (larger, smaller, org_cancelled) = seed_pending_org_deletions(&ts, &op, &admin.id).await;

    // Walk cursor pages with limit=1.
    let admin_id = admin.id;
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let url = match &cursor {
            Some(c) => format!("/operator/organizations/pending-deletions?limit=1&cursor={c}"),
            None => "/operator/organizations/pending-deletions?limit=1".to_owned(),
        };
        let page: PendingOrgDeletionPage = op.get(&url).await.ok_json();
        assert!(page.entries.len() <= 1, "limit=1 cap");
        for entry in page.entries {
            assert!(entry.requested_at > 0, "requestedAt positive");
            assert!(entry.purge_due_at > 0, "purgeDueAt positive");
            assert_eq!(
                entry.requested_by.as_deref(),
                Some(admin_id.as_str()),
                "requestedBy matches requester"
            );
            seen.push(entry.org_id);
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(
        seen,
        vec![larger, smaller],
        "ordered soonest purgeDueAt first; live ({org_live}) and cancelled ({org_cancelled}) excluded"
    );

    // Parameter validation.
    for (query, param) in [
        ("limit=0", "limit"),
        ("limit=201", "limit"),
        ("cursor=bad", "cursor"),
    ] {
        let resp = op
            .get(&format!(
                "/operator/organizations/pending-deletions?{query}"
            ))
            .await;
        resp.check_status(StatusCode::BAD_REQUEST);
        assert_eq!(resp.value()["errors"][0]["parameter"], param, "{query}");
    }

    // Auth enforcement: un-stepped-up admin 403, non-admin 403, PAT 403.
    unstepped
        .get("/operator/organizations/pending-deletions")
        .await
        .check_status(StatusCode::FORBIDDEN);
    ts.client2
        .get("/operator/organizations/pending-deletions")
        .await
        .check_status(StatusCode::FORBIDDEN);
    let pat = issue_pat(&op, ROOT_WORKSPACE_ID).await;
    let pat_resp = ts
        .client_with_token(&pat)
        .get("/operator/organizations/pending-deletions")
        .await;
    pat_resp.check_status(StatusCode::FORBIDDEN);
    assert_eq!(
        pat_resp.error_reason(),
        "token_forbidden_endpoint",
        "PAT forbidden on pending-deletions"
    );

    ts.teardown().await;
}

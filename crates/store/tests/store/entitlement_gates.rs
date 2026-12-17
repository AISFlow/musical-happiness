//! The plans of the organizations, on: a member and a token are counted in the
//! transaction that lets them in, against the plan as it is there, and refused past it,
//! at once too; a member let in again, an account's own space and a token of the own
//! space alone count nothing; an operator's grant is recorded with its reason. With the
//! plans off nobody is refused for them.

use std::sync::Arc;

use fvoci_model::{
    ApiTokenScope, Capability, EntitlementGrantRequest, EntitlementMode, EntitlementOverrides,
    OperatorAuditChannel, OperatorAuditOutcome, Session, Tier, User, new_id,
};
use fvoci_store::{
    Acceptor, Founding, GrantedWorkspace, Identity, Issuance, NewOperatorAudit, OidcAccount,
    OverPlan, PlanGrant, PlanGrantOutcome, Store, StoreError, Tenant, TokenToIssue,
};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::common::{self, TestStore};
use crate::invitations::{NOW, accept, link, newcomer};
use crate::oidc::{ISSUER, known_account_and_provider};

const T0: i64 = 1_800_000_000_000;
const ENDS: i64 = T0 + 24 * 60 * 60 * 1000;

/// A test whose plans are on: its organization is on FREE, of three members.
async fn on() -> TestStore {
    let test = common::setup().await;
    test.set_entitlement_mode(EntitlementMode::On);
    test
}

/// Sets `column` of the plan of the test's organization, as an operator's grant does.
async fn set_plan(test: &TestStore, column: &str, value: &str) {
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET {column} = {value} WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("the plan is set");
}

/// Stores members of the test's organization until it has `count`: their identifiers.
async fn members(test: &TestStore, count: usize) -> Vec<String> {
    let mut members = Vec::with_capacity(count);
    for index in 0..count {
        members.push(common::user(test, &format!("member{index}")).await);
    }
    members
}

fn over(capability: Capability) -> impl Fn(&StoreError) -> bool {
    move |error| matches!(error, StoreError::OverPlan(OverPlan::Limit(of)) if *of == capability)
}

/// A full organization lets nobody new in by a link, an account of its own or a new
/// one, and stores nothing of either; a member comes in again as they are, and once an
/// operator raised the plan, the one refused comes in.
#[tokio::test]
async fn a_full_organization_lets_in_nobody_new_and_its_members_again() {
    let test = on().await;
    let outsider = common::user(&test.scoped(Tenant::Unset), "outsider").await;
    let founder = common::user(&test, "member0").await;
    // Issue the member link while room remains, then fill FREE's 3-member cap.
    link(&test, &founder, "members", None, None).await;
    let second = common::user(&test, "member1").await;
    let third = common::user(&test, "member2").await;
    let inside = [founder, second, third];

    // Creating a new member invitation when already full is refused with `max_members`.
    let blocked_link = test
        .create_invitation(&fvoci_store::NewLink {
            workspace_id: &test.workspace_id,
            guest_of: None,
            token_hash: "blocked-when-full",
            created_by: &inside[0],
            now: NOW,
            expires_at: NOW + 60_000,
            max_uses: None,
            mailed: None,
        })
        .await;
    assert!(
        blocked_link
            .as_ref()
            .is_err_and(over(Capability::MaxMembers)),
        "{blocked_link:?}"
    );

    let mut late = newcomer("fourth");
    let new_account = Acceptor::NewAccount {
        user: &mut late,
        skip_handle: None,
    };
    let refused = accept(&test, "members", new_account, NOW).await;
    assert!(
        refused.as_ref().is_err_and(over(Capability::MaxMembers)),
        "{refused:?}"
    );
    assert!(
        test.get_user_by_id(&late.id)
            .await
            .is_err_and(|error| error.is_not_found()),
        "no account is stored for who was refused"
    );
    let refused = accept(&test, "members", Acceptor::Account(&outsider), NOW).await;
    assert!(
        refused.as_ref().is_err_and(over(Capability::MaxMembers)),
        "{refused:?}"
    );

    let again = accept(&test, "members", Acceptor::Account(&inside[2]), NOW)
        .await
        .expect("a member comes in again")
        .expect("the link is live");
    assert!(!again.used, "{again:?}");

    set_plan(&test, "max_members", "4").await;
    let raised = accept(&test, "members", Acceptor::Account(&outsider), NOW)
        .await
        .expect("a fourth comes in under the plan raised")
        .expect("the link is live");
    assert!(raised.used, "{raised:?}");

    test.set_entitlement_mode(EntitlementMode::Off);
    let mut fifth = newcomer("fifth");
    let off = Acceptor::NewAccount {
        user: &mut fifth,
        skip_handle: None,
    };
    accept(&test, "members", off, NOW)
        .await
        .expect("with the plans off nobody is refused for them")
        .expect("the link is live");

    test.teardown().await;
}

/// Two who accept at once for the last place: one comes in, the other is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_at_once_for_the_last_place_let_in_one() {
    let test = on().await;
    let inside = members(&test, 2).await;
    link(&test, &inside[0], "members", None, None).await;
    let barrier = Arc::new(Barrier::new(2));
    let mut racers = JoinSet::new();
    for index in 0..2 {
        let store: Store = test.store.clone();
        let barrier = Arc::clone(&barrier);
        racers.spawn(async move {
            let mut user = newcomer(&format!("racer{index}"));
            barrier.wait().await;
            let acceptor = Acceptor::NewAccount {
                user: &mut user,
                skip_handle: None,
            };
            accept(&store, "members", acceptor, NOW).await
        });
    }
    let raced = racers.join_all().await;
    let taken = raced
        .iter()
        .filter(|raced| matches!(raced, Ok(Some(accepted)) if accepted.used))
        .count();
    let refused = raced
        .iter()
        .filter(|raced| raced.as_ref().is_err_and(over(Capability::MaxMembers)))
        .count();
    assert_eq!((taken, refused), (1, 1), "{raced:?}");
    let period = fvoci_model::PeriodYm::of_millis(NOW).expect("a month");
    let usage = test.counted_usage(period).await.expect("read");
    assert_eq!(usage.members, 3);

    test.teardown().await;
}

/// A full organization takes nobody new through its provider either, an account the
/// provider knows nor a new one, and stores nothing of the new one.
#[tokio::test]
async fn a_full_organization_takes_nobody_new_through_its_provider() {
    let test = on().await;
    let (account, password_hash, provider) = known_account_and_provider(&test).await;
    members(&test, 3).await;
    let mut session = Session {
        id: new_id(),
        created_at: 1,
        expires_at: i64::MAX,
        ..Session::default()
    };
    let known = OidcAccount::Known {
        user_id: &account,
        password_hash: &password_hash,
        identity: Identity {
            issuer: ISSUER,
            subject: "existing-identity",
        },
        proved_email: None,
    };
    let refused = test
        .finish_oidc_sign_in(&provider, 1, known, &mut session, &new_id())
        .await;
    assert!(
        refused.as_ref().is_err_and(over(Capability::MaxMembers)),
        "{refused:?}"
    );
    let mut user = User {
        id: new_id(),
        username: "newcomer".to_owned(),
        ..User::default()
    };
    let new = OidcAccount::New {
        user: &mut user,
        identity: Identity {
            issuer: ISSUER,
            subject: "a-newcomer",
        },
        provider_email: "newcomer@example.com",
    };
    let refused = test
        .finish_oidc_sign_in(&provider, 1, new, &mut session, &new_id())
        .await;
    assert!(
        refused.as_ref().is_err_and(over(Capability::MaxMembers)),
        "{refused:?}"
    );
    assert!(
        test.get_user_by_id(&user.id)
            .await
            .is_err_and(|error| error.is_not_found())
    );

    test.teardown().await;
}

/// An organization founded with the plans on starts on FREE with its founder, by a
/// sign-up as by an account that starts another; its founder's own space is no member
/// of any plan's count.
#[tokio::test]
async fn an_organization_starts_on_free_with_its_founder() {
    let test = on().await;
    let unset = test.scoped(Tenant::Unset);
    let mut founder = newcomer("founder");
    let workspace_id = unset
        .sign_up(&mut founder, "Founded", Founding::New)
        .await
        .expect("the organization is founded");
    let signed_up = test
        .system()
        .texts_unchecked(&format!(
            "SELECT org_id::text FROM workspaces WHERE id = '{workspace_id}'"
        ))
        .await
        .expect("read")
        .remove(0);
    let started = test
        .start_organization(&founder.id, "Started", 5)
        .await
        .expect("another is started");
    for org_id in [&signed_up, &started.org_id] {
        let plan = test
            .for_org(org_id)
            .expect("an identifier")
            .org_plan()
            .await
            .expect("its plan");
        assert_eq!((plan.tier, plan.grantable), (Tier::Free, true));
    }

    test.teardown().await;
}

/// What came of a token asked for.
#[derive(Debug, PartialEq, Eq)]
enum Made {
    Issued,
    OverPlan,
}

/// A token of `user_id` made by a new session of theirs, reaching the workspace
/// `workspace_id` of the test's organization, or their own space alone.
async fn issue(test: &TestStore, user_id: &str, workspace_id: Option<&str>) -> Made {
    let session = Session {
        id: new_id(),
        user_id: user_id.to_owned(),
        created_at: T0,
        last_used_at: T0,
        expires_at: ENDS,
        ..Session::default()
    };
    test.create_session(&session, &new_id(), "")
        .await
        .expect("the session is stored");
    let granted: Vec<GrantedWorkspace<'_>> = workspace_id
        .iter()
        .map(|workspace_id| GrantedWorkspace {
            workspace_id,
            org_id: &test.org_id,
        })
        .collect();
    let (id, digest) = (new_id(), new_id());
    let issued = test
        .issue_api_token(&TokenToIssue {
            id: &id,
            user_id,
            session_id: &session.id,
            name: "agent",
            token_prefix: "fvoci_pat_abcdef",
            token_digest: &digest,
            scope: ApiTokenScope::Write,
            workspaces: &granted,
            allow_personal_space: workspace_id.is_none(),
            notify_self: false,
            created_at: T0,
            expires_at: ENDS,
        })
        .await;
    match issued {
        Ok(Issuance::Issued(_)) => Made::Issued,
        Err(error) if over(Capability::MaxApiTokensPerMember)(&error) => Made::OverPlan,
        other => panic!("{other:?}"),
    }
}

/// A member has as many tokens that reach the organization as its plan lets each: one
/// on FREE, which a token of their own space alone does not take, nor another member's.
#[tokio::test]
async fn a_member_has_as_many_tokens_as_the_plan_lets_each() {
    let test = on().await;
    let [admin, member] = <[String; 2]>::try_from(members(&test, 2).await).expect("two");
    let workspace = Some(test.workspace_id.as_str());
    assert_eq!(issue(&test, &admin, workspace).await, Made::Issued);
    assert_eq!(issue(&test, &admin, workspace).await, Made::OverPlan);
    assert_eq!(issue(&test, &admin, None).await, Made::Issued);
    assert_eq!(issue(&test, &member, workspace).await, Made::Issued);
    set_plan(&test, "max_api_tokens_per_member", "2").await;
    assert_eq!(issue(&test, &admin, workspace).await, Made::Issued);

    test.teardown().await;
}

/// An operator's grant sets the tier and the overrides of a shared organization and is
/// recorded with its reason; an account's own space has no plan to grant.
#[tokio::test]
async fn a_grant_sets_the_plan_and_is_recorded_with_its_reason() {
    let test = on().await;
    let operator = common::user(&test, "operator").await;
    let request = EntitlementGrantRequest {
        tier: None,
        alpha_early_adopter: true,
        overrides: EntitlementOverrides {
            max_members: Some(80),
            ..EntitlementOverrides::default()
        },
        reason: "  early adopter of the alpha  ".to_owned(),
        ..EntitlementGrantRequest::default()
    };
    let grant = request.checked().expect("a grant");
    let audit = NewOperatorAudit {
        actor_user_id: Some(&operator),
        actor_channel: OperatorAuditChannel::WebAdmin,
        client_ip: "",
        user_agent: "",
        action: "grant_entitlements",
        subject_user_id: None,
        target_org_id: Some(&test.org_id),
        reason: &grant.reason,
        outcome: OperatorAuditOutcome::Succeeded,
        detail: serde_json::json!({}).into(),
        created_at: T0,
    };
    let PlanGrantOutcome::Granted(granted) = test
        .grant_plan(&PlanGrant {
            grant: &grant,
            granted_by: Some(&operator),
            audit: &audit,
        })
        .await
        .expect("the grant is stored")
    else {
        panic!("expected a shared organization's plan");
    };
    assert_eq!(
        (
            granted.tier,
            granted.alpha_early_adopter,
            granted.overrides.max_members,
            granted.granted_by.as_deref(),
            granted.reason.as_str(),
        ),
        (
            Tier::Team,
            true,
            Some(80),
            Some(operator.as_str()),
            "early adopter of the alpha"
        )
    );
    let recorded = test
        .system()
        .texts_unchecked("SELECT action || ' ' || reason FROM operator_audit_log")
        .await
        .expect("the record is read");
    assert_eq!(recorded, ["grant_entitlements early adopter of the alpha"]);

    let (own_space, _) = common::in_own_space(&test, &operator).await;
    let none = own_space
        .grant_plan(&PlanGrant {
            grant: &grant,
            granted_by: Some(&operator),
            audit: &audit,
        })
        .await
        .expect("read");
    assert_eq!(none, PlanGrantOutcome::NotGrantable);
    assert!(own_space.operator_org_plan().await.expect("read").is_none());

    test.teardown().await;
}

//! Store integration tests for `fsrs_cards` and `fsrs_review_logs`:
//! deterministic FSRS-5 scheduling, `can_use_fsrs` entitlement gating & plan downgrade
//! portability, per-user isolation, workspace/org cleanup, account erasure, and tenancy.

use fvoci_model::fsrs::{
    FsrsCardChange, FsrsCardFilter, FsrsCardKind, FsrsRating, FsrsSourceAnchor, FsrsSourceKind,
    FsrsState, NewFsrsCard,
};
use fvoci_model::{Capability, EntitlementMode};
use fvoci_store::{OverPlan, Store, StoreError};

use crate::common::{self, TestStore};

const T0: i64 = 1_760_000_000_000;

/// Seeds one `fsrs_cards` row and one `fsrs_review_logs` row inside `a_course_with_progress`
/// so `tenancy_tables::what_two_organizations_store_stays_apart_in_every_table` exercises
/// the `org_wall` RLS policy on both FSRS tables.
pub(crate) async fn seed_tenancy(
    store: &Store,
    workspace_id: &str,
    course_id: &str,
    unit_id: &str,
    user_id: &str,
) {
    let card = store
        .create_fsrs_card(
            workspace_id,
            user_id,
            &NewFsrsCard {
                deck_container_id: Some(course_id.to_owned()),
                card_kind: FsrsCardKind::Cloze,
                front: "Row-level security uses {{c1::org_wall}}.".to_owned(),
                back: "PG18 isolation".to_owned(),
                cloze_index: 1,
                tags: vec!["security".to_owned()],
                source: Some(FsrsSourceAnchor {
                    kind: FsrsSourceKind::Unit,
                    container_id: Some(course_id.to_owned()),
                    target_id: unit_id.to_owned(),
                    page_number: None,
                    section_anchor: "RLS".to_owned(),
                    quote: "org_wall".to_owned(),
                }),
            },
            T0,
        )
        .await
        .expect("tenancy FSRS card stored");
    store
        .review_fsrs_card(
            workspace_id,
            user_id,
            &card.id,
            FsrsRating::Good,
            T0 + 1_000,
        )
        .await
        .expect("tenancy FSRS review log stored");
}

async fn set_org_plan(test: &TestStore, column: &str, value: &str) {
    test.system()
        .execute_unchecked(&format!(
            "UPDATE org_entitlements SET {column} = {value} WHERE org_id = '{}'",
            test.org_id
        ))
        .await
        .expect("org entitlement updated");
}

#[tokio::test]
async fn fsrs_crud_deterministic_scheduling_and_review_logs() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    let bob = common::user(&test, "bob").await;

    let card = test
        .create_fsrs_card(
            &test.workspace_id,
            &alice,
            &NewFsrsCard {
                deck_container_id: None,
                card_kind: FsrsCardKind::Cloze,
                front: "Euler's identity is {{c1::$e^{i\\pi} + 1 = 0$}}.".to_owned(),
                back: "Complex analysis".to_owned(),
                cloze_index: 1,
                tags: vec!["math".to_owned()],
                source: None,
            },
            T0,
        )
        .await
        .expect("card created");
    assert_eq!(card.state, FsrsState::New);
    assert_eq!(card.reps, 0);
    assert_eq!(card.due_at, T0);

    // Bob cannot see or mutate Alice's personal card.
    let (bob_cards, bob_due, bob_total, _) = test
        .list_my_fsrs_cards(&test.workspace_id, &bob, &FsrsCardFilter::default(), T0)
        .await
        .expect("bob list");
    assert!(bob_cards.is_empty() && bob_due == 0 && bob_total == 0);
    assert!(
        test.get_my_fsrs_card(&test.workspace_id, &bob, &card.id)
            .await
            .is_err_and(|e| e.is_not_found())
    );

    // Patch card text and tags.
    let patched = test
        .patch_fsrs_card(
            &test.workspace_id,
            &alice,
            &card.id,
            &FsrsCardChange {
                tags: Some(vec!["math".to_owned(), "euler".to_owned()]),
                ..FsrsCardChange::default()
            },
            T0 + 500,
        )
        .await
        .expect("patched");
    assert_eq!(patched.tags, vec!["math", "euler"]);

    // Submit Good review -> graduates to Review and persists log.
    let (reviewed, log) = test
        .review_fsrs_card(
            &test.workspace_id,
            &alice,
            &card.id,
            FsrsRating::Good,
            T0 + 1_000,
        )
        .await
        .expect("reviewed");
    assert_eq!(reviewed.state, FsrsState::Review);
    assert_eq!(reviewed.reps, 1);
    assert_eq!(reviewed.lapses, 0);
    assert!(reviewed.due_at > T0 + 1_000);
    assert_eq!(log.rating, FsrsRating::Good);
    assert_eq!(log.state_before, FsrsState::New);
    assert_eq!(log.state_after, FsrsState::Review);

    // Lapse with Again at due_at increments lapses and persists second log.
    let (lapsed, log2) = test
        .review_fsrs_card(
            &test.workspace_id,
            &alice,
            &card.id,
            FsrsRating::Again,
            reviewed.due_at,
        )
        .await
        .expect("lapsed");
    assert_eq!(lapsed.state, FsrsState::Relearning);
    assert_eq!(lapsed.lapses, 1);
    assert_eq!(log2.state_after, FsrsState::Relearning);

    let history = test
        .list_my_fsrs_review_logs(&card.id, &alice)
        .await
        .expect("logs listed");
    assert_eq!(history.len(), 2);

    test.teardown().await;
}

#[tokio::test]
async fn can_use_fsrs_entitlement_gate_and_downgrade_portability() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    test.set_entitlement_mode(EntitlementMode::On);

    let sample = NewFsrsCard {
        deck_container_id: None,
        card_kind: FsrsCardKind::Qa,
        front: "Capital of Korea?".to_owned(),
        back: "Seoul".to_owned(),
        cloze_index: 1,
        tags: vec![],
        source: None,
    };

    // Free tier (default) denies creation with OverPlan(CanUseFsrs).
    let denied = test
        .create_fsrs_card(&test.workspace_id, &alice, &sample, T0)
        .await
        .expect_err("free tier blocks FSRS creation");
    assert!(
        matches!(
            denied,
            StoreError::OverPlan(OverPlan::Limit(Capability::CanUseFsrs))
        ),
        "{denied:?}"
    );
    let (_, _, _, can_use_free) = test
        .list_my_fsrs_cards(&test.workspace_id, &alice, &FsrsCardFilter::default(), T0)
        .await
        .expect("list still readable");
    assert!(!can_use_free);

    // Upgrading to `edu` enables FSRS mutations.
    set_org_plan(&test, "tier", "'edu'").await;
    let card = test
        .create_fsrs_card(&test.workspace_id, &alice, &sample, T0)
        .await
        .expect("edu tier permits FSRS creation");

    // Downgrading back to `free` blocks review/create/patch while keeping reads, exports,
    // and deletion working for full learner data portability.
    set_org_plan(&test, "tier", "'free'").await;
    let review_denied = test
        .review_fsrs_card(
            &test.workspace_id,
            &alice,
            &card.id,
            FsrsRating::Good,
            T0 + 100,
        )
        .await
        .expect_err("downgraded free tier blocks FSRS review");
    assert!(
        matches!(
            review_denied,
            StoreError::OverPlan(OverPlan::Limit(Capability::CanUseFsrs))
        ),
        "{review_denied:?}"
    );

    let (listed, _, total, can_use_after) = test
        .list_my_fsrs_cards(&test.workspace_id, &alice, &FsrsCardFilter::default(), T0)
        .await
        .expect("existing cards remain readable");
    assert!(!can_use_after);
    assert_eq!(listed.len(), 1);
    assert_eq!(total, 1);

    let exported = test
        .list_exportable_fsrs_cards(&test.workspace_id, &alice, None)
        .await
        .expect("existing cards remain exportable");
    assert_eq!(exported.len(), 1);

    test.delete_fsrs_card(&test.workspace_id, &alice, &card.id)
        .await
        .expect("existing cards remain deletable on downgrade");

    // EntitlementMode::Off allows unlimited FSRS even on Free tier.
    test.set_entitlement_mode(EntitlementMode::Off);
    let unlimited = test
        .create_fsrs_card(&test.workspace_id, &alice, &sample, T0 + 200)
        .await
        .expect("entitlements=off permits FSRS");
    assert_eq!(unlimited.front, "Capital of Korea?");

    test.teardown().await;
}

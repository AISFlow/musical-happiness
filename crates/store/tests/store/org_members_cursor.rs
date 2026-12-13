//! Integration tests for exact microsecond keyset cursor pagination on
//! `Store::org_members` (with search `q`) and `Store::pending_org_deletions`.

use fvoci_model::org_deletion::PendingOrgDeletionCursor;
use fvoci_model::org_members::OrgMemberCursor;
use fvoci_model::{OrgRole, PersonName, PersonNameChange};
use fvoci_store::OrgMembersFilter;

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

    // Search matches structured Korean name, Latin name, and literal `%_`, never email.
    for (query, want_id) in [
        ("김영환", Some(larger_id.as_str())),
        ("YOUNGHWAN", Some(larger_id.as_str())),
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

//! A library read for an export: what names its items first, then their metadata by bytes.

use fvoci_model::paper::PaperScope;
use fvoci_store::paper::{ExportKey, ExportedItem, MAX_EXPORT_ITEMS};

use crate::common;

/// Puts into the test workspace the rows of `select`: `(owner, item key, shared, title,
/// authors, citekey, minute)`, the last changed being of the last minute.
async fn put(test: &common::TestStore, select: &str) {
    let workspace = &test.workspace_id;
    test.execute_unchecked(&format!(
        "INSERT INTO library_items (org_id, owner_id, library_id, item_key, visibility, \
         workspace_id, title, authors, year, citekey, created_at, updated_at) \
         SELECT w.org_id, s.owner::uuid, 'users/1', s.item_key, \
         CASE WHEN s.shared THEN 'workspace' ELSE 'owner' END, \
         CASE WHEN s.shared THEN w.id END, s.title, s.authors, 2024, s.citekey, \
         TIMESTAMPTZ '2026-01-01 00:00:00Z' + s.minute * INTERVAL '1 minute', \
         TIMESTAMPTZ '2026-01-01 00:00:00Z' + s.minute * INTERVAL '1 minute' \
         FROM workspaces AS w, ({select}) \
         AS s(owner, item_key, shared, title, authors, citekey, minute) \
         WHERE w.id = '{workspace}'"
    ))
    .await
    .expect("the items are put");
}

/// Which of the items asked for were read.
fn places(read: &[ExportedItem]) -> Vec<usize> {
    read.iter().map(|one| one.at).collect()
}

/// The items are named and counted past what one export writes, without their metadata, and
/// their keys are their own or what that metadata makes.
#[tokio::test]
async fn a_library_is_named_and_counted_without_its_metadata() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_named").await;
    let bob = common::user(&test, "bob_named").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    // The keyed one's authors are none a reader takes: they are not read.
    put(
        &test,
        &format!(
            "SELECT '{alice}', 'G' || lpad(g::text, 7, '0'), false, 'Graph ' || g, \
             NULL::jsonb, 'graph' || g, g FROM generate_series(1, 1003) AS g \
             UNION ALL VALUES \
             ('{alice}', 'MADE0001', false, 'Attention, please', \
              '[{{\"family\":\"Kim\"}},{{\"family\":\"Lee\"}}]'::jsonb, NULL, 5000), \
             ('{alice}', 'KEYED001', true, 'Keyed', '[\"x\"]'::jsonb, 'Own2020', 4999), \
             ('{bob}', 'SECRET01', false, 'Secret', NULL::jsonb, 'secret', 6000)"
        ),
    )
    .await;
    let of = async |user: &str, scope| {
        test.library_to_export(user, &test.workspace_id, scope)
            .await
            .expect("read")
    };
    let all = of(&alice, PaperScope::All).await;
    assert_eq!(i64::try_from(all.items.len()), Ok(MAX_EXPORT_ITEMS));
    assert_eq!(all.total, 1_005);
    let [made, keyed, newest, ..] = all.items.as_slice() else {
        panic!("a thousand items");
    };
    let own = |key: &str| ExportKey::Own(key.parse().expect("a key"));
    assert_eq!(
        made.key,
        ExportKey::Made("kim2024attention".parse().expect("a key"))
    );
    assert_eq!((&keyed.key, keyed.is_shared), (&own("Own2020"), true));
    assert_eq!((&newest.key, newest.is_shared), (&own("graph1003"), false));
    let seen_by_bob = of(&bob, PaperScope::Shared).await;
    assert_eq!((seen_by_bob.items.len(), seen_by_bob.total), (1, 1));
    let his = of(&bob, PaperScope::Mine).await;
    assert_eq!((his.items.len(), his.total), (1, 1));
    test.teardown().await;
}

/// Metadata is read by its weight: in order, as many as there is room for, the first
/// whatever it weighs, and nothing of an item the caller sees no longer.
#[tokio::test]
async fn metadata_is_read_as_far_as_there_is_room_for_it() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_weighed").await;
    let bob = common::user(&test, "bob_weighed").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    common::works_in(&test, &test.workspace_id, &bob).await;
    let of_authors = |count: usize| {
        format!(
            "(SELECT jsonb_agg(jsonb_build_object('family', repeat('a', 1000))) \
             FROM generate_series(1, {count}))"
        )
    };
    let (light, heavy) = (of_authors(1), of_authors(500));
    put(
        &test,
        &format!(
            "VALUES ('{alice}', 'LIGHT001', true, 'a', {light}, 'a', 9), \
             ('{alice}', 'LIGHT002', true, 'b', {light}, 'b', 8), \
             ('{alice}', 'HEAVY001', true, 'c', {heavy}, 'c', 7), \
             ('{alice}', 'HEAVY002', true, 'd', {heavy}, 'd', 6), \
             ('{alice}', 'LIGHT003', true, 'e', {light}, 'e', 5)"
        ),
    )
    .await;
    let workspace = &test.workspace_id;
    let items = test
        .library_to_export(&bob, workspace, PaperScope::All)
        .await
        .expect("named")
        .items;
    assert_eq!(items.len(), 5);
    let read = async |from: usize, budget| {
        test.items_to_export(&bob, workspace, PaperScope::All, &items[from..], budget)
            .await
            .expect("read")
    };
    let light = read(0, 100_000).await;
    assert_eq!(places(&light), [0, 1]);
    assert!(light.iter().all(|one| (1_000..2_000).contains(&one.bytes)));
    assert_eq!(light[1].item.title.as_deref(), Some("b"));
    let first = read(2, 100_000).await;
    assert_eq!(places(&first), [0], "whatever it weighs");
    assert!(first[0].bytes > 500_000, "{}", first[0].bytes);
    assert_eq!(first[0].item.authors.as_ref().map(Vec::len), Some(500));
    // The bytes of all read so far count, not of each.
    assert_eq!(places(&read(2, 600_000).await), [0]);
    assert_eq!(places(&read(0, i64::MAX).await), [0, 1, 2, 3, 4]);

    test.execute_unchecked(
        "UPDATE library_items SET visibility = 'owner', workspace_id = NULL \
         WHERE item_key IN ('LIGHT001', 'HEAVY001')",
    )
    .await
    .expect("taken back");
    assert_eq!(places(&read(0, i64::MAX).await), [1, 3, 4]);
    assert_eq!(places(&read(0, 0).await), [1], "the first there is");
    assert_eq!(places(&read(2, 0).await), [1]);
    test.teardown().await;
}

/// The keys an export could give that items of its scope have are found by what they are
/// made of, each with whether its item is shared.
#[tokio::test]
async fn keys_are_found_by_what_they_are_made_of() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_stems").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    put(
        &test,
        &format!(
            "SELECT '{alice}', 'K' || lpad(g::text, 7, '0'), key <> 'mine2020', 't', \
             NULL::jsonb, key, g::int FROM unnest(ARRAY['Lee2020', 'lee2020-B', 'lee2020-703', \
             'lee2020a', 'lee2020-b-c', 'kim-2024', 'mine2020']) WITH ORDINALITY AS k(key, g)"
        ),
    )
    .await;
    let from = async |scope, stems: &[&str]| {
        let stems: Vec<String> = stems.iter().map(|&stem| stem.to_owned()).collect();
        let mut keys = test
            .citekeys_from(&alice, &test.workspace_id, scope, &stems)
            .await
            .expect("read");
        keys.sort();
        keys.into_iter()
            .map(|(key, is_shared)| format!("{key} {is_shared}"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        from(PaperScope::Shared, &["lee2020", "mine2020"]).await,
        ["lee2020 true", "lee2020-703 true", "lee2020-b true"]
    );
    assert_eq!(
        from(PaperScope::All, &["kim-2024", "mine2020"]).await,
        ["kim-2024 true", "mine2020 false"]
    );
    assert_eq!(from(PaperScope::Mine, &[]).await, [""; 0]);
    test.teardown().await;
}

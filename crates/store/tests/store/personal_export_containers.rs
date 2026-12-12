//! The containers of a workspace that hold the member's own records, for their
//! download (`Store::own_record_containers_page`): a page at a time, in the order they
//! were made, each once; and a diary only in the personal space its reader owns, though
//! another had written in it.

use fvoci_model::{
    Container, ContainerKind, ContainerKinds, ContainerVisibility, DiaryMaking, NewDiaryEntry,
    new_id,
};
use fvoci_store::Store;

use crate::common;
use crate::pages::stored;

/// Every container of `workspace_id` that holds the records of `user_id`, read `limit`
/// at a time, as the pages give them: the identifiers of each page.
async fn walked(
    store: &Store,
    (user_id, workspace_id): (&str, &str),
    limit: i64,
) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut after: Option<(i64, String)> = None;
    loop {
        let page = store
            .own_record_containers_page(
                (user_id, workspace_id),
                ContainerKinds::EVERY,
                after.as_ref().map(|(at, id)| (*at, id.as_str())),
                limit,
            )
            .await
            .expect("a page is read");
        let full = usize::try_from(limit).is_ok_and(|limit| page.len() == limit);
        after = page.last().map(|last| (last.created_at, last.id.clone()));
        pages.push(page.into_iter().map(|container| container.id).collect());
        if !full {
            return pages;
        }
        assert!(pages.len() <= 10, "the pages move on: {pages:?}");
    }
}

#[tokio::test]
async fn the_containers_come_a_page_at_a_time_in_the_order_they_were_made() {
    let test = common::setup().await;
    let user = common::user(&test, "kelly.kapoor").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut made = Vec::new();
    for kind in [
        ContainerKind::Board,
        ContainerKind::Wiki,
        ContainerKind::Journal,
    ] {
        made.push(stored(&test, &workspace, &user, kind).await.id);
    }

    let pages = walked(&test, (&user, &workspace), 1).await;
    assert_eq!(pages.concat(), made, "each once, oldest first: {pages:?}");
    assert!(pages.iter().all(|page| page.len() <= 1), "{pages:?}");
    assert_eq!(
        walked(&test, (&user, &workspace), 500).await,
        [made],
        "one page"
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_diary_is_only_in_the_walk_of_the_owner_of_its_space() {
    let test = common::setup().await;
    let owner = common::user(&test, "kelly.kapoor").await;
    let guest = common::user(&test, "ryan.howard").await;
    let own_org = test
        .system()
        .texts_unchecked(&format!(
            "SELECT CAST(id AS TEXT) FROM organizations WHERE owner_id = '{owner}'"
        ))
        .await
        .expect("the owner's space")[0]
        .clone();
    let own_ws = common::own_workspace(&test, &owner).await;
    let own = test.for_org(&own_org).expect("the space's handle");
    let diary = own
        .create_diary(
            Container {
                id: new_id(),
                workspace_id: own_ws.clone(),
                visibility: ContainerVisibility::Private,
                kind: ContainerKind::Diary,
                title: "Owner's diary".to_owned(),
                ..Container::default()
            },
            &owner,
            DiaryMaking::IfNone,
        )
        .await
        .expect("the diary is made")
        .diary;
    // A row no route makes, as the space takes nobody but its owner: an entry in its
    // diary written as another.
    let entry = NewDiaryEntry {
        date: "2026-12-12".to_owned(),
        mood: None,
        weather: String::new(),
        place: String::new(),
    };
    own.create_diary_entry(
        &diary.id,
        "2026-12-12".parse().expect("a day"),
        entry,
        1_000,
        &guest,
    )
    .await
    .expect("the guest's entry");

    assert_eq!(
        walked(&own, (&owner, &own_ws), 500).await.concat(),
        std::slice::from_ref(&diary.id),
        "the owner's diary is theirs"
    );
    assert_eq!(
        walked(&own, (&guest, &own_ws), 500).await.concat(),
        Vec::<String>::new(),
        "nothing of the diary is the guest's, though they wrote in it"
    );
    test.teardown().await;
}

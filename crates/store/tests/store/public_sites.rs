//! The sites of boards and wikis (`/s/{slug}`): kept in the container's organization,
//! one address over the server, found by it only while the site is enabled and its
//! organization's public links are on, searched in its own container alone, and never
//! a diary's nor anything of a user's own space.

use std::time::{Duration, Instant};

use fvoci_model::{
    Block, BlockType, Container, ContainerKind, ContainerVisibility, DiaryMaking, PublicLinkChange,
    PublicSite, new_id,
};
use fvoci_store::public_sites::SiteSearch;
use fvoci_store::{Store, StoreError, Taken};

use crate::boards::new_board;
use crate::common;

/// A container of `kind` of the test's workspace, by `user_id`.
async fn container(
    store: &Store,
    workspace_id: &str,
    kind: ContainerKind,
    user_id: &str,
) -> String {
    let mut made = Container {
        kind,
        title: format!("a {kind:?}"),
        ..new_board(&new_id(), workspace_id, ContainerVisibility::Open)
    };
    store
        .insert_container_with_admin(&mut made, user_id)
        .await
        .expect("the container is stored");
    made.id
}

/// A card of the board, or a page of the wiki, called `title`, by `user_id`.
async fn block(store: &Store, at: (&str, BlockType), title: &str, user_id: &str) -> String {
    let mut block = Block {
        id: new_id(),
        container_id: at.0.to_owned(),
        block_type: at.1,
        title: title.to_owned(),
        ..Block::default()
    };
    store
        .insert_block(&mut block, user_id)
        .await
        .expect("the block is stored");
    block.id
}

/// An enabled site of the container at `slug`.
fn site(container_id: &str, slug: &str) -> PublicSite {
    PublicSite {
        container_id: container_id.to_owned(),
        slug: slug.to_owned(),
        enabled: true,
        ..PublicSite::default()
    }
}

/// `board_id` shared by its link and published as a site at an address of `label`'s,
/// as `tenancy_tables` fills every table of an organization.
pub(crate) async fn shared_and_published(
    store: &Store,
    board_id: &str,
    user_id: &str,
    label: &str,
) {
    store
        .set_public_link(board_id, PublicLinkChange::On, &new_id(), user_id)
        .await
        .expect("the board is shared");
    let slug = format!("{}-site", label.replace('.', "-"));
    store
        .put_public_site(&site(board_id, &slug), user_id)
        .await
        .expect("the board is a site");
}

/// What a search of the site of `container_id` for `words` finds: the titles.
async fn found(
    store: &Store,
    container_id: &str,
    kind: ContainerKind,
    words: &[&str],
) -> Vec<String> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let search = SiteSearch {
        container_id,
        kind,
        words: &words,
        limit: 30,
        by: Instant::now() + Duration::from_secs(10),
    };
    let hits = store.search_public_site(&search).await.expect("searched");
    hits.expect("in time")
        .into_iter()
        .map(|hit| hit.title)
        .collect()
}

/// A site is kept, found by its address while it is enabled, and its address is one
/// over the server: another container, of another organization too, is refused it.
#[tokio::test]
async fn a_site_has_an_address_no_other_has_and_is_found_by_it_while_enabled() {
    let test = common::setup().await;
    let user_id = common::user(&test, "ann").await;
    let wiki = container(&test, &test.workspace_id, ContainerKind::Wiki, &user_id).await;
    let board = container(&test, &test.workspace_id, ContainerKind::Board, &user_id).await;

    assert_eq!(
        test.public_site(&wiki).await.expect("read"),
        None,
        "never published"
    );
    let kept = test
        .put_public_site(&site(&wiki, "handbook"), &user_id)
        .await
        .expect("kept");
    assert!(kept.updated_at > 0, "{kept:?}");
    assert_eq!(kept.slug, "handbook");
    let by = format!("SELECT modified_by::text FROM public_sites WHERE container_id = '{wiki}'");
    let recorded = test.system().texts_unchecked(&by).await.expect("read");
    assert_eq!(
        recorded,
        std::slice::from_ref(&user_id),
        "who published it is recorded"
    );
    let opened = test
        .system()
        .open_public_site("handbook")
        .await
        .expect("looked up");
    let opened = opened.expect("an enabled site is found");
    assert_eq!(
        (
            opened.org_id.as_str(),
            opened.kind,
            opened.site.container_id.as_str()
        ),
        (test.org_id.as_str(), ContainerKind::Wiki, wiki.as_str())
    );

    let taken = test
        .put_public_site(&site(&board, "handbook"), &user_id)
        .await;
    assert!(
        matches!(taken, Err(StoreError::Conflict(Taken::SiteSlug))),
        "{taken:?}"
    );
    let system = test.system();
    let (other_org, other_workspace) = common::organization(&system, "other").await;
    let other = system.for_org(&other_org).expect("an identifier");
    let bob = common::user(&other, "bob").await;
    common::works_in(&other, &other_workspace, &bob).await;
    let theirs = container(&other, &other_workspace, ContainerKind::Board, &bob).await;
    let taken = other
        .put_public_site(&site(&theirs, "handbook"), &bob)
        .await;
    assert!(
        matches!(taken, Err(StoreError::Conflict(Taken::SiteSlug))),
        "another organization's site has the address too: {taken:?}"
    );

    let off = PublicSite {
        enabled: false,
        ..site(&wiki, "handbook")
    };
    test.put_public_site(&off, &user_id).await.expect("kept");
    let opened = test
        .system()
        .open_public_site("handbook")
        .await
        .expect("looked up");
    assert!(opened.is_none(), "a site taken down is not found");
    assert!(test.delete_public_site(&wiki).await.expect("deleted"));
    other
        .put_public_site(&site(&theirs, "handbook"), &bob)
        .await
        .expect("a forgotten address is free");
    test.teardown().await;
}

/// The organization's kill switch: while its public links are off, none of its sites is
/// found by its address.
#[tokio::test]
async fn a_site_of_an_organization_whose_public_links_are_off_is_not_found() {
    let test = common::setup().await;
    let user_id = common::user(&test, "ann").await;
    let board = container(&test, &test.workspace_id, ContainerKind::Board, &user_id).await;
    test.put_public_site(&site(&board, "roadmap"), &user_id)
        .await
        .expect("kept");
    let system = test.system();
    assert!(
        system
            .open_public_site("roadmap")
            .await
            .expect("looked up")
            .is_some()
    );

    let org_id = &test.org_id;
    system
        .execute_unchecked(&format!(
            "UPDATE organizations SET public_links = false WHERE id = '{org_id}'"
        ))
        .await
        .expect("the public links are off");
    assert!(
        system
            .open_public_site("roadmap")
            .await
            .expect("looked up")
            .is_none()
    );
    test.teardown().await;
}

/// A diary is never a site, nor is a board of a user's own space: the database refuses
/// the row whoever writes it.
#[tokio::test]
async fn a_diary_and_what_is_of_a_users_own_space_are_never_sites() {
    let test = common::setup().await;
    let user_id = common::user(&test, "ann").await;
    let (own, own_workspace) = common::in_own_space(&test, &user_id).await;
    let diary = Container {
        kind: ContainerKind::Diary,
        ..new_board(&new_id(), &own_workspace, ContainerVisibility::Private)
    };
    let diary = own
        .create_diary(diary, &user_id, DiaryMaking::Another)
        .await
        .expect("made")
        .diary
        .id;
    let own_board = container(&own, &own_workspace, ContainerKind::Board, &user_id).await;

    let refused = own
        .put_public_site(&site(&diary, "my-diary"), &user_id)
        .await;
    assert!(
        matches!(refused, Err(StoreError::NotFound(_))),
        "a diary is no board nor wiki: {refused:?}"
    );
    // Past the store, as the role of the tests in each organization: only the trigger
    // refuses.
    let role = test.database_connection();
    let insert = |org: &str, container_id: &str, slug: &str| {
        format!(
            "SELECT set_config('fvoci.org', '{org}', false); \
             INSERT INTO public_sites (org_id, container_id, slug, enabled, updated_at) \
             VALUES ('{org}', '{container_id}', '{slug}', true, now())"
        )
    };
    let shared_board = container(&test, &test.workspace_id, ContainerKind::Board, &user_id).await;
    let made = common::try_execute_raw(&role, &insert(&test.org_id, &shared_board, "ours")).await;
    assert!(
        made.is_ok(),
        "a board of a shared organization is a site: {made:?}"
    );
    let org = own_org_of(&test, &user_id).await;
    for (container_id, slug) in [(&diary, "my-diary"), (&own_board, "my-board")] {
        let refused = common::try_execute_raw(&role, &insert(&org, container_id, slug)).await;
        let code = refused
            .as_ref()
            .err()
            .and_then(sqlx::Error::as_database_error)
            .and_then(sqlx::error::DatabaseError::code)
            .map(std::borrow::Cow::into_owned);
        assert_eq!(code.as_deref(), Some("23001"), "{slug}: {refused:?}");
    }
    test.teardown().await;
}

/// The organization of the user's own space.
async fn own_org_of(test: &common::TestStore, user_id: &str) -> String {
    let query = format!("SELECT CAST(id AS TEXT) FROM organizations WHERE owner_id = '{user_id}'");
    let found = test.system().texts_unchecked(&query).await.expect("read");
    found.into_iter().next().expect("one space")
}

/// A search of a site finds the cards of its board, or the pages of its wiki, that hold
/// every word, the titles that hold them all first, and nothing of another container nor
/// a card template.
#[tokio::test]
async fn a_search_of_a_site_finds_what_is_in_its_container_alone() {
    let test = common::setup().await;
    let user_id = common::user(&test, "ann").await;
    let board = container(&test, &test.workspace_id, ContainerKind::Board, &user_id).await;
    let other = container(&test, &test.workspace_id, ContainerKind::Board, &user_id).await;
    let wiki = container(&test, &test.workspace_id, ContainerKind::Wiki, &user_id).await;
    let card = BlockType::Card;
    block(&test, (&board, card), "Refund policy", &user_id).await;
    block(&test, (&board, card), "Shipping", &user_id).await;
    block(&test, (&other, card), "Refund elsewhere", &user_id).await;
    block(
        &test,
        (&wiki, BlockType::Page),
        "Refund of the wiki",
        &user_id,
    )
    .await;
    let mut template = Block {
        id: new_id(),
        container_id: board.clone(),
        block_type: BlockType::Card,
        title: "Refund template".to_owned(),
        ..Block::default()
    };
    template.mark_template();
    test.insert_block(&mut template, &user_id)
        .await
        .expect("stored");

    let kind = ContainerKind::Board;
    assert_eq!(
        found(&test, &board, kind, &["refund"]).await,
        ["Refund policy"]
    );
    assert_eq!(
        found(&test, &board, kind, &["REFUND", "policy"]).await,
        ["Refund policy"]
    );
    let none: [&str; 0] = [];
    assert_eq!(
        found(&test, &board, kind, &["refund", "nowhere"]).await,
        none
    );
    assert_eq!(found(&test, &board, kind, &[""]).await, none);
    assert_eq!(
        found(&test, &wiki, ContainerKind::Wiki, &["refund"]).await,
        ["Refund of the wiki"]
    );
    assert!(
        found(&test, &wiki, ContainerKind::Board, &["refund"])
            .await
            .is_empty(),
        "a wiki holds no cards"
    );
    test.teardown().await;
}

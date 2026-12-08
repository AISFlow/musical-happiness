//! What the knowledge graph of a workspace is read from: every statement is held to the
//! containers it is given and to what a graph shows of them.

use fvoci_model::{
    Block, BlockType, Body, CardPropertyDefinition, Container, ContainerKind, ContainerVisibility,
    DiaryMaking, JsonMap, PropertyType, new_id,
};
use fvoci_store::{GraphLink, RelationTargets, Store};
use serde_json::json;

use crate::boards::new_board;
use crate::body_links::body_naming;
use crate::common;

/// A container of `kind` in the workspace, made by the user.
async fn container(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    kind: ContainerKind,
) -> String {
    let mut made = Container {
        kind,
        ..new_board(&new_id(), workspace_id, ContainerVisibility::Private)
    };
    store
        .insert_container_with_admin(&mut made, user_id)
        .await
        .expect("the container is stored");
    made.id
}

/// A block of the container below `parent_id`, with the body and the fields.
async fn block(
    store: &Store,
    on: &str,
    parent_id: &str,
    block_type: BlockType,
    body: Option<Body>,
    fields: JsonMap,
    user_id: &str,
) -> String {
    let mut made = Block {
        id: new_id(),
        container_id: on.to_owned(),
        parent_id: parent_id.to_owned(),
        block_type,
        title: format!("{block_type} title"),
        body,
        fields,
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut made), user_id).await;
    made.id
}

/// A body that shows the view of a board.
fn body_showing(view_id: &str) -> Option<Body> {
    Body::parse(json!({"type": "doc", "content": [
        {"type": "boardView", "attrs": {"viewId": view_id}},
    ]}))
    .expect("the body may be stored")
}

fn template() -> JsonMap {
    serde_json::from_value(json!({"isTemplate": true})).expect("fields")
}

/// The links read, as `(source, target, target type)`: the card's to the page, a link to
/// the view a page shows, the comment's folded into its card's, and none to what is `left_out`.
fn check_folded(
    pairs: &[(&str, &str, BlockType)],
    card: &str,
    page: &str,
    view: &str,
    left_out: &[&str],
) {
    assert!(pairs.contains(&(card, page, BlockType::Page)), "{pairs:?}");
    assert!(
        pairs
            .iter()
            .any(|(_, target, kind)| *target == view && *kind == BlockType::View),
        "a view shown: {pairs:?}"
    );
    for absent in left_out {
        assert!(
            !pairs.iter().any(|(_, target, _)| target == absent),
            "{absent}: {pairs:?}"
        );
    }
    // The comment's link is its card's; the template's is none.
    assert_eq!(
        pairs.iter().filter(|(source, ..)| *source == card).count(),
        2,
        "{pairs:?}"
    );
    assert_eq!(pairs.len(), 3, "{pairs:?}");
}

#[tokio::test]
async fn links_are_folded_held_to_their_containers_and_cut_at_the_limit() {
    let test = common::setup().await;
    let store = &test.store;
    let user = common::user(store, "kevin.malone").await;
    let workspace_id = common::workspace_of(store, &[&user]).await;
    let mut board = new_board(&new_id(), &workspace_id, ContainerVisibility::Private);
    board.card_properties.push(CardPropertyDefinition::new(
        "rel".to_owned(),
        "Related",
        PropertyType::Relation,
    ));
    store
        .insert_container_with_admin(&mut board, &user)
        .await
        .expect("the board is stored");
    let board = board.id;
    let wiki = container(store, &workspace_id, &user, ContainerKind::Wiki).await;
    let elsewhere = container(store, &workspace_id, &user, ContainerKind::Board).await;
    let none = JsonMap::new;
    let page = block(store, &wiki, "", BlockType::Page, None, none(), &user).await;
    let other_page = block(store, &wiki, "", BlockType::Page, None, none(), &user).await;
    let hidden = block(store, &elsewhere, "", BlockType::Card, None, none(), &user).await;
    let view = block(store, &board, "", BlockType::View, None, none(), &user).await;
    let model = block(store, &board, "", BlockType::Card, None, template(), &user).await;
    let card = block(
        store,
        &board,
        "",
        BlockType::Card,
        body_naming("see", &[&page, &hidden, &model]),
        none(),
        &user,
    )
    .await;
    // Duplicate mention of `page` deduplicates with the card's own link; `other_page`
    // folds into its parent card.
    block(
        store,
        &board,
        &card,
        BlockType::Comment,
        body_naming("said", &[&page, &other_page]),
        none(),
        &user,
    )
    .await;
    block(
        store,
        &wiki,
        &page,
        BlockType::Page,
        body_showing(&view),
        none(),
        &user,
    )
    .await;
    block(
        store,
        &board,
        "",
        BlockType::Card,
        body_naming("a template names", &[&page]),
        template(),
        &user,
    )
    .await;

    let shown = [board.as_str(), &wiki];
    let read = store.graph_links(&shown, None, 10).await.expect("read");
    assert!(!read.more);
    let pairs: Vec<(&str, &str, BlockType)> = read
        .links
        .iter()
        .map(|link| {
            (
                link.source_id.as_str(),
                link.target_id.as_str(),
                link.target_type,
            )
        })
        .collect();
    check_folded(&pairs, &card, &page, &view, &[&hidden, &model]);

    let cut = store.graph_links(&shown, None, 2).await.expect("read");
    assert_eq!(cut.links.len(), 2);
    assert!(cut.more);
    let centered = store
        .graph_links(&shown, Some(&wiki), 10)
        .await
        .expect("read");
    assert_eq!(centered.links.len(), 3, "every link touches the wiki");
    let on_board_alone = store.graph_links(&[&board], None, 10).await.expect("read");
    assert!(on_board_alone.links.is_empty(), "{on_board_alone:?}");
    test.teardown().await;
}

#[tokio::test]
async fn blocks_are_cards_pages_and_units_of_the_containers_and_no_template() {
    let test = common::setup().await;
    let store = &test.store;
    let user = common::user(store, "oscar.martinez").await;
    let workspace_id = common::workspace_of(store, &[&user]).await;
    let mut board = new_board(&new_id(), &workspace_id, ContainerVisibility::Private);
    board.card_properties.push(CardPropertyDefinition::new(
        "rel".to_owned(),
        "Related",
        PropertyType::Relation,
    ));
    store
        .insert_container_with_admin(&mut board, &user)
        .await
        .expect("the board is stored");
    let board = board.id;
    let elsewhere = container(store, &workspace_id, &user, ContainerKind::Board).await;
    let none = JsonMap::new;
    let first = block(store, &board, "", BlockType::Card, None, none(), &user).await;
    let second = block(store, &board, "", BlockType::Card, None, none(), &user).await;
    let model = block(store, &board, "", BlockType::Card, None, template(), &user).await;
    let view = block(store, &board, "", BlockType::View, None, none(), &user).await;
    let hidden = block(store, &elsewhere, "", BlockType::Card, None, none(), &user).await;

    let asked = [first.as_str(), &second, &model, &view, &hidden];
    let mut found: Vec<String> = store
        .graph_blocks(&[&board], &[BlockType::Card, BlockType::View], &asked)
        .await
        .expect("read")
        .into_iter()
        .map(|block| block.id)
        .collect();
    found.sort_unstable();
    let mut expected = vec![first.clone(), second.clone()];
    expected.sort_unstable();
    assert_eq!(found, expected);
    let pages = store
        .graph_blocks(&[&board], &[BlockType::Page], &asked)
        .await
        .expect("read");
    assert!(pages.is_empty(), "{pages:?}");

    let recent = store
        .graph_recent_blocks(&[&board], &[BlockType::Card], 1)
        .await
        .expect("read");
    assert_eq!(recent.len(), 1);
    assert!(recent[0].id == first || recent[0].id == second);
    let all = store
        .graph_recent_blocks(&[&board, &elsewhere], &[BlockType::Card], 10)
        .await
        .expect("read");
    assert_eq!(all.len(), 3, "{all:?}");
    test.teardown().await;
}

#[tokio::test]
async fn a_diary_a_template_and_another_workspace_are_no_container_of_a_graph() {
    let test = common::setup().await;
    let user = common::user(&test.store, "angela.martin").await;
    let (own, own_workspace) = common::in_own_space(&test, &user).await;
    let made = own
        .create_diary(
            crate::diaries::new_diary(&own_workspace),
            &user,
            DiaryMaking::Another,
        )
        .await
        .expect("a diary");
    let board = container(&own, &own_workspace, &user, ContainerKind::Board).await;
    let mut model = Container {
        is_template: true,
        ..new_board(&new_id(), &own_workspace, ContainerVisibility::Private)
    };
    own.insert_container_with_admin(&mut model, &user)
        .await
        .expect("a template");
    let asked = [made.diary.id.as_str(), &board, &model.id, &new_id()];
    let shown = own
        .graph_containers(&own_workspace, &asked)
        .await
        .expect("read");
    assert_eq!(
        shown.into_iter().collect::<Vec<_>>(),
        std::slice::from_ref(&board)
    );
    let elsewhere = own.graph_containers(&new_id(), &asked).await.expect("read");
    assert!(elsewhere.is_empty(), "{elsewhere:?}");
    test.teardown().await;
}

/// A block of `block_type` on `on`, under `parent_id`, whose body names `targets`.
async fn naming_block(
    store: &Store,
    on: &str,
    parent_id: &str,
    block_type: BlockType,
    targets: &[&str],
    user_id: &str,
) -> String {
    let body = body_naming("see", targets);
    block(
        store,
        on,
        parent_id,
        block_type,
        body,
        JsonMap::new(),
        user_id,
    )
    .await
}

/// The links that touch some blocks, for a step of a local graph: those their bodies and
/// the comments on them name, and those that name them, held to the containers given and
/// cut at the limit; a transclusion is a link as a reference is.
#[tokio::test]
async fn the_links_touching_blocks_are_both_ways_held_to_the_containers_and_cut() {
    let test = common::setup().await;
    let store = &test.store;
    let user = common::user(store, "creed.bratton").await;
    let workspace_id = common::workspace_of(store, &[&user]).await;
    let mut board = new_board(&new_id(), &workspace_id, ContainerVisibility::Private);
    board.card_properties.push(CardPropertyDefinition::new(
        "rel".to_owned(),
        "Related",
        PropertyType::Relation,
    ));
    store
        .insert_container_with_admin(&mut board, &user)
        .await
        .expect("the board is stored");
    let board = board.id;
    let wiki = container(store, &workspace_id, &user, ContainerKind::Wiki).await;
    let elsewhere = container(store, &workspace_id, &user, ContainerKind::Board).await;
    let none = JsonMap::new;
    let page = block(store, &wiki, "", BlockType::Page, None, none(), &user).await;
    let far = block(store, &board, "", BlockType::Card, None, none(), &user).await;
    let hidden = block(store, &elsewhere, "", BlockType::Card, None, none(), &user).await;
    let shows_page = Body::parse(json!({"type": "doc", "content": [
        {"type": "transclusion", "attrs": {"id": page, "heading": "Plan"}},
    ]}))
    .expect("the body may be stored");
    let card = block(
        store,
        &board,
        "",
        BlockType::Card,
        shows_page,
        none(),
        &user,
    )
    .await;
    naming_block(store, &board, &card, BlockType::Comment, &[&far], &user).await;
    naming_block(store, &board, "", BlockType::Card, &[&card], &user).await;
    naming_block(store, &elsewhere, "", BlockType::Card, &[&card], &user).await;
    naming_block(store, &wiki, "", BlockType::Page, &[&far, &hidden], &user).await;

    let shown = [board.as_str(), &wiki];
    let read = store
        .graph_links_touching(&shown, &[&card], 10)
        .await
        .expect("read");
    assert!(!read.more);
    let mut pairs: Vec<(&str, &str)> = read
        .links
        .iter()
        .map(|link| (link.source_id.as_str(), link.target_id.as_str()))
        .collect();
    pairs.sort_unstable();
    assert_eq!(
        pairs.len(),
        3,
        "the shown page, the comment's card, a namer: {pairs:?}"
    );
    assert!(pairs.contains(&(card.as_str(), page.as_str())), "{pairs:?}");
    assert!(pairs.contains(&(card.as_str(), far.as_str())), "{pairs:?}");
    assert_eq!(
        pairs.iter().filter(|(_, target)| *target == card).count(),
        1,
        "what names it from a container not given is not read: {pairs:?}"
    );

    let cut = store
        .graph_links_touching(&shown, &[&card], 2)
        .await
        .expect("read");
    assert_eq!(cut.links.len(), 2);
    assert!(cut.more);
    for nothing in [
        store.graph_links_touching(&shown, &[], 10).await,
        store.graph_links_touching(&[], &[&card], 10).await,
        store.graph_links_touching(&shown, &[&card], 0).await,
    ] {
        assert_eq!(nothing.expect("read").links, Vec::<GraphLink>::new());
    }
    test.teardown().await;
}

/// `graph_links_among` keeps only edges whose both ends are chosen (including views of
/// chosen containers), deduplicates repeated comment mentions, and excludes unchosen
/// neighbors so out-of-depth links never trigger `more = true`.
#[tokio::test]
async fn links_among_constrains_both_ends_and_deduplicates_comments() {
    let test = common::setup().await;
    let store = &test.store;
    let user = common::user(store, "stanley.hudson").await;
    let workspace_id = common::workspace_of(store, &[&user]).await;
    let mut board = new_board(&new_id(), &workspace_id, ContainerVisibility::Private);
    board.card_properties.push(CardPropertyDefinition::new(
        "rel".to_owned(),
        "Related",
        PropertyType::Relation,
    ));
    store
        .insert_container_with_admin(&mut board, &user)
        .await
        .expect("the board is stored");
    let board = board.id;
    let wiki = container(store, &workspace_id, &user, ContainerKind::Wiki).await;
    let none = JsonMap::new;
    let view = block(store, &board, "", BlockType::View, None, none(), &user).await;
    let a = block(store, &wiki, "", BlockType::Page, None, none(), &user).await;
    let b = block(
        store,
        &wiki,
        "",
        BlockType::Page,
        body_showing(&view),
        none(),
        &user,
    )
    .await;
    let outside = block(store, &wiki, "", BlockType::Page, None, none(), &user).await;
    let c = naming_block(store, &wiki, "", BlockType::Page, &[&a, &outside], &user).await;
    for _ in 0..5 {
        naming_block(store, &wiki, &c, BlockType::Comment, &[&a, &outside], &user).await;
    }

    let shown = [board.as_str(), &wiki];
    let chosen_blocks = [a.as_str(), &b, &c];
    let without_board = store
        .graph_links_among(&shown, &chosen_blocks, &[], 10)
        .await
        .expect("read");
    assert!(!without_board.more);
    assert_eq!(
        without_board
            .links
            .iter()
            .map(|l| (l.source_id.as_str(), l.target_id.as_str()))
            .collect::<Vec<_>>(),
        vec![(c.as_str(), a.as_str())],
        "deduplicated c -> a only, no outside, no view"
    );

    let with_board = store
        .graph_links_among(&shown, &chosen_blocks, &[&board], 10)
        .await
        .expect("read");
    assert!(!with_board.more);
    let pairs: Vec<(&str, &str)> = with_board
        .links
        .iter()
        .map(|l| (l.source_id.as_str(), l.target_id.as_str()))
        .collect();
    assert_eq!(pairs.len(), 2, "{pairs:?}");
    assert!(pairs.contains(&(c.as_str(), a.as_str())));
    assert!(pairs.contains(&(b.as_str(), view.as_str())));
    test.teardown().await;
}

/// `graph_cards_relating_to` finds non-template cards on a board whose relation property
/// names a target card, ignoring templates and other properties.
#[tokio::test]
async fn cards_relating_to_finds_incoming_relations_without_templates() {
    let test = common::setup().await;
    let store = &test.store;
    let user = common::user(store, "phyllis.vance").await;
    let workspace_id = common::workspace_of(store, &[&user]).await;
    let mut board = new_board(&new_id(), &workspace_id, ContainerVisibility::Private);
    board.card_properties.push(CardPropertyDefinition::new(
        "rel".to_owned(),
        "Related",
        PropertyType::Relation,
    ));
    store
        .insert_container_with_admin(&mut board, &user)
        .await
        .expect("the board is stored");
    let board = board.id;
    let target = block(
        store,
        &board,
        "",
        BlockType::Card,
        None,
        JsonMap::new(),
        &user,
    )
    .await;
    let rel_fields = |is_tpl: bool| -> JsonMap {
        let mut map: JsonMap = serde_json::from_value(json!({
            "properties": {"rel": [{"card": target, "kind": "fs"}]}
        }))
        .expect("fields");
        if is_tpl {
            map.insert("isTemplate".to_owned(), json!(true));
        }
        map
    };
    let incoming = block(
        store,
        &board,
        "",
        BlockType::Card,
        None,
        rel_fields(false),
        &user,
    )
    .await;
    block(
        store,
        &board,
        "",
        BlockType::Card,
        None,
        rel_fields(true),
        &user,
    )
    .await;
    let unrelated = block(
        store,
        &board,
        "",
        BlockType::Card,
        None,
        JsonMap::new(),
        &user,
    )
    .await;

    let found = store
        .graph_cards_relating_to(
            &[RelationTargets {
                board_id: &board,
                property_ids: &["rel"],
                target_ids: &[&target],
            }],
            10,
        )
        .await
        .expect("read");
    assert!(!found.more);
    let ids: Vec<&str> = found.cards.iter().map(|(id, ..)| id.as_str()).collect();
    assert_eq!(
        ids,
        vec![incoming.as_str()],
        "excludes template and {unrelated}"
    );
    test.teardown().await;
}

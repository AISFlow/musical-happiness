//! Integration tests for board storage, memberships, templates, trash, and administrator
//! invariants. Every user, workspace, and board is stored with a generated UUID identifier,
//! and malformed text names nothing.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use fvoci_model::{
    Block, BlockType, Body, CardPropertyDefinition, Category, Container, ContainerKind,
    ContainerMember, ContainerPatch, ContainerRole, ContainerVisibility, FileRecord, JsonMap,
    MinimumRole, PropertyType, PublicContainers, PublicLinkChange, Subscription, new_id,
};
use fvoci_store::{BlockFilter, Joined, MemberChange, Purged, Store, StoreError};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::calls::not_found;
use crate::common::{self, TestStore};
use crate::rows::{self, blocks_of, boards_seen, member, new_block, save_members, stored_board};

mod concurrent;
mod members;
mod templates;
mod trash;

/// Text that is not an identifier, and so names no row.
pub(crate) const NOT_AN_ID: &str = "nonexistent-id";

/// An identifier that nothing has, and text that is no identifier.
fn of_nothing() -> [String; 2] {
    [new_id(), NOT_AN_ID.to_owned()]
}

/// A test's store, with a user and a workspace.
async fn start() -> (TestStore, String, String) {
    let test = common::setup().await;
    let user = common::user(&test, "user").await;
    let workspace = common::workspace(&test).await;
    (test, user, workspace)
}

/// A board with the three members nearly every test sets.
pub(crate) fn new_board(
    id: &str,
    workspace_id: &str,
    board_type: ContainerVisibility,
) -> Container {
    Container {
        id: id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        visibility: board_type,
        ..Container::default()
    }
}

/// An open board of the workspace, not stored yet.
fn open_board(workspace_id: &str) -> Container {
    new_board(&new_id(), workspace_id, ContainerVisibility::Open)
}

pub(crate) fn object(value: Value) -> JsonMap {
    serde_json::from_value(value).expect("the value is a JSON object")
}

/// The definition of a card property that holds a text.
fn text_property(id: &str, name: &str) -> CardPropertyDefinition {
    CardPropertyDefinition::new(id, name, PropertyType::Text)
}

fn sorted<const N: usize>(ids: [&str; N]) -> Vec<String> {
    let mut ids: Vec<String> = ids.into_iter().map(str::to_owned).collect();
    ids.sort();
    ids
}

pub(crate) fn sorted_board_ids<'a>(boards: impl IntoIterator<Item = &'a Container>) -> Vec<String> {
    let mut ids: Vec<String> = boards.into_iter().map(|board| board.id.clone()).collect();
    ids.sort();
    ids
}

fn sorted_by_id(mut boards: Vec<Container>) -> Vec<Container> {
    boards.sort_by(|a, b| a.id.cmp(&b.id));
    boards
}

fn sorted_user_ids(members: &[ContainerMember]) -> Vec<String> {
    let mut ids: Vec<String> = members.iter().map(|one| one.user_id.clone()).collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn get_container() {
    let (test, user, workspace) = start().await;
    let mut board = open_board(&workspace);
    test.insert_container(&mut board, &user).await.unwrap();

    let stored = test.get_container(&board.id).await.unwrap();
    assert_eq!(stored, board, "what was stored is the caller's board");
    assert_eq!([&stored.created_by, &stored.modified_by], [&user, &user]);
    assert!(stored.created_at != 0 && stored.updated_at != 0);
    assert_eq!(stored.workspace_id, workspace);
    assert_eq!(stored.visibility, ContainerVisibility::Open);

    for id in of_nothing() {
        let error = test.get_container(&id).await.expect_err("no such board");
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
        assert!(error.is_not_found(), "got {error:?}");
        assert_eq!(error.to_string(), "{boards} not found", "board {id}");
    }
}

/// A user finds the boards of a workspace they are a member of, and its open boards if
/// those are asked for.
#[tokio::test]
async fn get_containers_for_user_and_workspace() {
    use ContainerVisibility::{Open, Private};
    let test = common::setup().await;
    let [user, other] = rows::users(&test, ["user", "other-user"]).await;
    let first = common::workspace_of(&test, &[&user, &other]).await;
    let second = common::workspace_of(&test, &[&user, &other]).await;
    let both = PublicContainers::Include;
    assert_eq!(boards_seen(&test, (&user, &first), both).await, []);

    let mut own = Vec::new();
    for (workspace, visibility) in [(&first, Open), (&first, Private), (&second, Open)] {
        let mut board = new_board(&new_id(), workspace, visibility);
        let made = test.insert_container_with_admin(&mut board, &user).await;
        made.expect("a board of the user's is stored");
        own.push(board);
    }
    let of_second = own.pop().expect("three boards");
    let mut of_other = Vec::new();
    for visibility in [Open, Private, Private] {
        let mut board = new_board(&new_id(), &first, visibility);
        test.insert_container(&mut board, &other).await.unwrap();
        of_other.push(board);
    }

    let theirs_alone = boards_seen(&test, (&user, &first), PublicContainers::Exclude).await;
    assert_eq!(sorted_by_id(theirs_alone), sorted_by_id(own.clone()));
    own.push(of_other.swap_remove(0));
    let with_the_open_one = boards_seen(&test, (&user, &first), both).await;
    assert_eq!(sorted_by_id(with_the_open_one), sorted_by_id(own));
    assert_eq!(
        boards_seen(&test, (&user, &second), both).await,
        [of_second]
    );
}

/// Boards asked for by their identifiers are all found, or the error names what was
/// asked for.
#[tokio::test]
async fn get_containers_in_workspace_by_ids() {
    let test = common::setup().await;
    let user = common::user(&test, "user").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let one = stored_board(&test, &workspace, &user).await;
    let two = stored_board(&test, &workspace, &user).await;

    for ids in [of_nothing(), [new_id(), one.clone()]] {
        let found = test.get_containers_in_workspace_by_ids(&ids, &workspace);
        let error = found.await.expect_err("not all of them are there");
        assert!(error.is_not_found(), "got {error:?}");
        let StoreError::NotAllFound { entity, ids: asked } = &error else {
            panic!("{ids:?}: got {error:?}");
        };
        assert_eq!((*entity, &asked[..]), ("board", &ids[..]));
    }
    let ids = [one, two];
    let found = test.get_containers_in_workspace_by_ids(&ids, &workspace);
    assert_eq!(
        sorted_board_ids(&found.await.unwrap()),
        sorted([&ids[0], &ids[1]])
    );
}

#[tokio::test]
async fn insert_container() {
    let (test, user, workspace) = start().await;
    for visibility in [ContainerVisibility::Open, ContainerVisibility::Private] {
        let id = new_id();
        let mut board = new_board(&id, &workspace, visibility);
        test.insert_container(&mut board, &user).await.unwrap();
        assert_eq!((&board.id, board.visibility), (&id, visibility), "kept");
        assert!(board.created_at != 0 && board.updated_at != 0, "{board:?}");
        assert_eq!(board.deleted_at, None, "the board is not deleted");
        assert_eq!([&board.created_by, &board.modified_by], [&user, &user]);
    }

    // A board must belong to a workspace: one without is refused, and nothing is stored.
    let mut board = open_board("");
    let error = test.insert_container(&mut board, &user).await.unwrap_err();
    assert!(
        matches!(&error, StoreError::InvalidId(invalid) if invalid.is_empty()),
        "got {error:?}"
    );
    not_found(test.get_container(&board.id).await);
    board.workspace_id.clone_from(&workspace);
    test.insert_container(&mut board, &user).await.unwrap();
    assert_eq!(board.visibility, ContainerVisibility::Open);
}

/// What is patched, the board as it was, the patch, and what it changes of the board.
type PatchCase = (&'static str, Container, ContainerPatch, fn(&mut Container));

/// A patch changes what it names, who modified the board last and when, and nothing else.
#[tokio::test]
async fn patch_container() {
    let (test, user, workspace) = start().await;
    let editor = common::user(&test, "editor").await;
    let title = ContainerPatch {
        title: Some("A new title".to_owned()),
        ..ContainerPatch::default()
    };
    for id in of_nothing() {
        not_found(test.patch_container(&id, &title, &user).await);
    }

    let board = open_board(&workspace);
    let cases: [PatchCase; 4] = [
        (
            "the title and the description",
            Container {
                title: "A simple title".to_owned(),
                description: "A simple description".to_owned(),
                ..board.clone()
            },
            ContainerPatch {
                description: Some("A new description".to_owned()),
                ..title
            },
            |board| {
                board.title = "A new title".to_owned();
                board.description = "A new description".to_owned();
            },
        ),
        (
            "one property added, one removed",
            Container {
                properties: object(json!({ "one": "1", "two": "2" })),
                ..board.clone()
            },
            ContainerPatch {
                updated_properties: object(json!({ "three": "3" })),
                deleted_properties: vec!["one".to_owned()],
                ..ContainerPatch::default()
            },
            |board| {
                board.properties = object(json!({ "two": "2", "three": "3" }));
            },
        ),
        (
            "the visibility, and none of the properties",
            Container {
                properties: object(json!({ "prop1": "val1" })),
                card_properties: vec![text_property("prop2", "val2")],
                ..board.clone()
            },
            ContainerPatch {
                visibility: Some(ContainerVisibility::Private),
                ..ContainerPatch::default()
            },
            |board| {
                board.visibility = ContainerVisibility::Private;
            },
        ),
        (
            "one card property renamed, one removed",
            Container {
                card_properties: ["1", "2", "3"]
                    .map(|n| text_property(&format!("prop{n}"), &format!("val{n}")))
                    .to_vec(),
                ..board
            },
            ContainerPatch {
                updated_card_properties: vec![text_property("prop1", "newval1")],
                deleted_card_properties: vec!["prop2".to_owned()],
                ..ContainerPatch::default()
            },
            |board| {
                board.card_properties.remove(1);
                board.card_properties[0].name = "newval1".to_owned();
            },
        ),
    ];
    for (what, given, patch, change) in cases {
        let mut board = Container {
            id: new_id(),
            ..given.clone()
        };
        test.insert_container(&mut board, &user).await.unwrap();
        assert_eq!(
            (&board.properties, &board.card_properties, board.visibility),
            (&given.properties, &given.card_properties, given.visibility),
            "{what}: as it was given"
        );
        assert_eq!(board.created_by, user, "{what}: the creator");

        let patched = test.patch_container(&board.id, &patch, &editor).await;
        let mut patched = patched.unwrap_or_else(|error| panic!("{what}: {error:?}"));
        change(&mut board);
        board.modified_by.clone_from(&editor);
        board.updated_at = patched.updated_at;
        // The definitions are compared without regard to their order.
        for board in [&mut board, &mut patched] {
            board.card_properties.sort_by(|a, b| a.id.cmp(&b.id));
        }
        assert_eq!(patched, board, "{what}");
    }
}

/// The creator of a board made so administers it: the membership returned is the one stored.
#[tokio::test]
async fn insert_container_with_admin() {
    let test = common::setup().await;
    let user = common::user(&test, "user").await;
    let workspace = common::workspace_of(&test, &[&user]).await;
    let mut board = open_board(&workspace);
    let made = test.insert_container_with_admin(&mut board, &user).await;
    let made = made.expect("the board and its admin are inserted");
    assert_eq!([&board.created_by, &board.modified_by], [&user, &user]);
    assert_eq!(made, admin_of(&board.id, &user));
    assert_eq!(members_of(&test, &board.id).await, [made]);
}

/// An update of a board writes its title and its visibility. Whatever the caller says of
/// its workspace, its creator and its creation time, those stay as they are stored.
#[tokio::test]
async fn insert_container_update_keeps_workspace_creator_and_creation_time() {
    let (test, creator, workspace) = start().await;
    let editor = common::user(&test, "editor").await;
    let another_workspace = common::workspace(&test).await;
    let mut board = open_board(&workspace);
    test.insert_container(&mut board, &creator).await.unwrap();

    // None of it, another of each, and the same again.
    for (claimed_workspace, claimed_creator, claimed_created_at) in [
        (&another_workspace, "", 0),
        (&another_workspace, editor.as_str(), 12_345),
        (&workspace, creator.as_str(), board.created_at),
    ] {
        let title = format!("Updated by a caller who claims {claimed_created_at}");
        let mut update = Container {
            title: title.clone(),
            created_by: claimed_creator.to_owned(),
            created_at: claimed_created_at,
            ..new_board(&board.id, claimed_workspace, ContainerVisibility::Private)
        };
        test.insert_container(&mut update, &editor).await.unwrap();
        let stored = test.get_container(&board.id).await.unwrap();
        assert_eq!(update, stored, "the caller's board is the stored board");
        assert_eq!(
            stored,
            Container {
                title,
                visibility: ContainerVisibility::Private,
                modified_by: editor.clone(),
                updated_at: stored.updated_at,
                ..board.clone()
            },
            "claimed: {claimed_workspace}, {claimed_creator:?}, {claimed_created_at}"
        );
    }
}

/// A board is not stored with a malformed card property definition, whether it is
/// inserted or patched, and the stored board stays as it was.
#[tokio::test]
async fn boards_with_malformed_card_property_definitions_are_not_stored() {
    let (test, user, workspace) = start().await;
    let mut board = Container {
        card_properties: vec![text_property("", "no id")],
        ..open_board(&workspace)
    };
    let error = test.insert_container(&mut board, &user).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "card property definition 1 needs a non-empty string as id"
    );
    not_found(test.get_container(&board.id).await);

    board.card_properties = vec![text_property("p1", "Status")];
    test.insert_container(&mut board, &user).await.unwrap();
    let patch = ContainerPatch {
        title: Some("renamed".to_owned()),
        updated_card_properties: vec![text_property("p2", "One"), text_property("p2", "Two")],
        ..ContainerPatch::default()
    };
    let refused = test.patch_container(&board.id, &patch, &user).await;
    let error = refused.expect_err("two definitions of one id").to_string();
    assert!(
        error.contains("two card property definitions have the id \"p2\""),
        "got {error}"
    );
    let stored = test.get_container(&board.id).await.unwrap();
    assert_eq!(
        stored, board,
        "neither the definitions nor the title changed"
    );
}

// Trash behavior: deleted boards and blocks move to trash tables and can be restored or purged.

/// A membership that administers the board.
fn admin_of(board_id: &str, user_id: &str) -> ContainerMember {
    member(board_id, user_id, ContainerRole::Admin)
}

/// A membership that may edit the board and does not administer it.
fn editor_of(board_id: &str, user_id: &str) -> ContainerMember {
    member(board_id, user_id, ContainerRole::Editor)
}

fn sorted_members(mut members: Vec<ContainerMember>) -> Vec<ContainerMember> {
    members.sort_by(|a, b| a.user_id.cmp(&b.user_id));
    members
}

/// The memberships of a board, sorted by user.
async fn members_of(store: &Store, board_id: &str) -> Vec<ContainerMember> {
    let members = store.get_members_for_container(board_id).await;
    sorted_members(members.expect("the members are read"))
}

/// Subscribes a user to a card.
async fn subscribe(store: &Store, card_id: &str, user_id: &str) {
    let subscription = Subscription {
        block_type: BlockType::Card,
        block_id: card_id.to_owned(),
        user_id: user_id.to_owned(),
        notified_at: 0,
        created_at: 0,
        deleted_at: None,
    };
    let subscribed = store.create_subscription(subscription).await;
    subscribed.expect("the subscription is stored");
}

/// The identifiers of the blocks a user subscribes to, sorted.
async fn subscribed_block_ids(store: &Store, user_id: &str) -> Vec<String> {
    let subscriptions = store.get_subscriptions(user_id).await;
    let subscriptions = subscriptions.expect("the subscriptions are read");
    let mut ids: Vec<String> = subscriptions.into_iter().map(|one| one.block_id).collect();
    ids.sort();
    ids
}

/// A board with everything that hangs on one.
struct FullBoard {
    workspace_id: String,
    /// Made the board and administers it.
    admin_id: String,
    /// May edit the board, has it in a sidebar category and subscribes to its card.
    editor_id: String,
    board: Container,
    /// A view and a card on the board, a text on the card and a checkbox on the text,
    /// sorted by identifier.
    blocks: Vec<Block>,
    /// The identifier of the card.
    card_id: String,
    /// The memberships as they read while the board exists, sorted by user.
    members: Vec<ContainerMember>,
    file: FileRecord,
}

impl FullBoard {
    async fn store(store: &Store) -> Self {
        let [admin_id, editor_id] = rows::users(store, ["admin", "editor"]).await;
        let workspace_id = common::workspace_of(store, &[&admin_id]).await;
        let mut board = Container {
            title: "Roadmap".to_owned(),
            description: "What comes when".to_owned(),
            icon: "🗺".to_owned(),
            show_description: true,
            minimum_role: MinimumRole::Commenter,
            properties: object(json!({ "color": "blue" })),
            card_properties: vec![text_property("status", "Status")],
            ..new_board(&new_id(), &workspace_id, ContainerVisibility::Private)
        };
        let made = store.insert_container_with_admin(&mut board, &admin_id);
        made.await.expect("the board and its administrator");
        save_members(store, &[editor_of(&board.id, &editor_id)]).await;
        let members = members_of(store, &board.id).await;

        let view = new_block(&board.id, "", BlockType::View);
        let card = new_block(&board.id, "", BlockType::Card);
        let text = new_block(&board.id, &card.id, BlockType::Card);
        let checkbox = new_block(&board.id, &text.id, BlockType::Attachment);
        let card_id = card.id.clone();
        let mut blocks = vec![view, card, text, checkbox];
        let stored = store.insert_blocks(&mut blocks, &admin_id).await;
        stored.expect("the blocks are stored");
        blocks.sort_by(|a, b| a.id.cmp(&b.id));

        let file = FileRecord {
            name: "diagram.png".to_owned(),
            created_at: board.created_at,
            ..file_of(&board.id, "7f3a9c.png")
        };
        let recorded = store.save_file_record(&file).await;
        recorded.expect("the file record is stored");
        let on = PublicLinkChange::On;
        let shared = store.set_public_link(&board.id, on, "read-token", &admin_id);
        shared.await.expect("the board is shared");

        let category = Category {
            id: new_id(),
            name: "Plans".to_owned(),
            user_id: editor_id.clone(),
            workspace_id: workspace_id.clone(),
            created_at: board.created_at,
            updated_at: board.created_at,
            ..Category::default()
        };
        let made = store.create_category(&category).await;
        made.expect("the category is stored");
        let filed = std::slice::from_ref(&board.id);
        let filed = store.add_update_category_container(&editor_id, &category.id, filed);
        filed.await.expect("the board is filed under the category");
        subscribe(store, &card_id, &editor_id).await;

        Self {
            workspace_id,
            admin_id,
            editor_id,
            board,
            blocks,
            card_id,
            members,
            file,
        }
    }

    async fn delete(&self, store: &Store, deleter_id: &str) {
        let deleted = store.delete_container(&self.board.id, deleter_id).await;
        deleted.expect("the board is deleted");
    }

    async fn restore(&self, store: &Store, restorer_id: &str) -> Container {
        let restored = store.undelete_container(&self.board.id, restorer_id).await;
        restored.expect("the board is restored")
    }

    /// The boards the editor has filed in their one category.
    async fn filed_by_editor(&self, store: &Store) -> Vec<String> {
        let categories = store.get_user_category_containers(&self.editor_id, &self.workspace_id);
        let categories = categories.await.expect("the categories are read");
        assert_eq!(categories.len(), 1, "the category stays: {categories:?}");
        let filed = categories[0].container_metadata.iter();
        filed.map(|one| one.container_id.clone()).collect()
    }

    /// The board is shared with nobody (no link, or one turned off without its token) and
    /// the subscribers to its card match `want`.
    async fn assert_unshared_and_watchers(&self, store: &Store, want: &[&str]) {
        match store.get_public_link(&self.board.id).await {
            Ok(link) => assert!(!link.enabled && link.token.is_empty(), "a link is left on"),
            Err(error) => assert!(error.is_not_found(), "got {error:?}"),
        }
        let subs = store.get_subscribers_for_block(&self.card_id).await;
        let subs = subs.expect("the subscribers are read");
        let got: BTreeSet<&str> = subs.iter().map(|one| one.user_id.as_str()).collect();
        assert_eq!(subs.len(), want.len(), "card watchers: {subs:?}");
        assert_eq!(got, want.iter().copied().collect(), "card watchers");
    }
}

/// Stores a board with a card and a text on the card, and returns the identifiers of
/// the board, the card and the text.
async fn board_with_card_and_text(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
) -> (String, String, String) {
    let board_id = stored_board(store, workspace_id, user_id).await;
    let card = new_block(&board_id, "", BlockType::Card);
    let text = new_block(&board_id, &card.id, BlockType::Attachment);
    let (card_id, text_id) = (card.id.clone(), text.id.clone());
    let stored = store.insert_blocks(&mut [card, text], user_id).await;
    stored.expect("the blocks are stored");
    (board_id, card_id, text_id)
}

/// When a board in the trash was deleted, in milliseconds since the Unix epoch.
async fn deleted_at(store: &Store, board_id: &str) -> i64 {
    let deleted = store.get_deleted_container(board_id).await;
    let deleted = deleted.expect("the board is in the trash");
    deleted.container.deleted_at.expect("deletion time")
}

/// A file record of the board, not stored yet.
fn file_of(board_id: &str, stored_name: &str) -> FileRecord {
    FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: stored_name.to_owned(),
        name: format!("uploaded as {stored_name}"),
        extension: ".png".to_owned(),
        size: 2048,
        path: format!("boards/{board_id}/{stored_name}"),
        created_at: 1,
        ..FileRecord::default()
    }
}

/// How many boards the tests of races go through.
pub(crate) const RACE_ROUNDS: usize = 25;

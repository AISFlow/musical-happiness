//! The rows many tests begin with: users, boards, memberships and blocks.

use fvoci_model::{
    Block, BlockType, Container, ContainerKinds, ContainerMember, ContainerRole,
    ContainerVisibility, PublicContainers, new_id,
};
use fvoci_store::{BlockFilter, Store};

use crate::common;

/// Stores a user of each name, as [`common::user`] does.
pub(crate) async fn users<const N: usize>(store: &Store, names: [&str; N]) -> [String; N] {
    let mut users = names.map(str::to_owned);
    for user in &mut users {
        *user = common::user(store, user).await;
    }
    users
}

/// Stores an open board of a workspace, without members, and returns its identifier.
pub(crate) async fn stored_board(store: &Store, workspace_id: &str, user_id: &str) -> String {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    let stored = store.insert_container(&mut board, user_id).await;
    stored.expect("the board is stored");
    board.id
}

/// The boards of a workspace that the user finds.
pub(crate) async fn boards_seen(
    store: &Store,
    (user_id, workspace_id): (&str, &str),
    public: PublicContainers,
) -> Vec<Container> {
    store
        .get_containers_for_user_and_workspace(
            user_id,
            workspace_id,
            public,
            ContainerKinds::BOARDS,
        )
        .await
        .expect("the boards are read")
}

/// A membership of a board with a role of its own.
pub(crate) fn member(board_id: &str, user_id: &str, role: ContainerRole) -> ContainerMember {
    ContainerMember {
        container_id: board_id.to_owned(),
        user_id: user_id.to_owned(),
        role,
        synthetic: false,
        inherited_role: None,
    }
}

/// Stores each membership, whatever there is of it.
pub(crate) async fn save_members(store: &Store, members: &[ContainerMember]) {
    for member in members {
        let saved = store.save_member(member).await;
        saved.expect("the member is stored");
    }
}

/// A block of a board: on the block `parent_id`, or directly on the board if that is
/// empty.
pub(crate) fn new_block(board_id: &str, parent_id: &str, block_type: BlockType) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        parent_id: parent_id.to_owned(),
        title: format!("a {}", block_type.as_str()),
        block_type,
        ..Block::default()
    }
}

/// The blocks of a board that exist, sorted by identifier.
pub(crate) async fn blocks_of(store: &Store, board_id: &str) -> Vec<Block> {
    let blocks = store.get_blocks(&BlockFilter::container(board_id)).await;
    let mut blocks = blocks.expect("the blocks are read");
    blocks.sort_by(|a, b| a.id.cmp(&b.id));
    blocks
}

//! A board in the trash: what goes with it, what comes back with it, and what the purge
//! removes.

use super::*;
use fvoci_store::testing::time_sql;

/// Deletes the board as `by`, an instant after whatever went before it.
async fn delete_later(store: &Store, board_id: &str, by: &str) {
    tokio::time::sleep(Duration::from_millis(5)).await;
    let deleted = store.delete_container(board_id, by).await;
    deleted.expect("the board is deleted");
}

/// What a board is made of is not found once the board is deleted, and is in the trash as
/// it was, marked as deleted when the board was, and by whom.
#[tokio::test]
async fn delete_container_moves_the_board_and_what_is_its_own_to_the_trash() {
    let test = common::setup().await;
    let full = FullBoard::store(&test).await;
    let by = common::user(&test, "deleter").await;
    let board_id = full.board.id.as_str();
    full.delete(&test, &by).await;

    not_found(test.get_container(board_id).await);
    assert_eq!(blocks_of(&test, board_id).await, []);
    assert_eq!(members_of(&test, board_id).await, []);
    let of_admin = test.get_members_for_user(&full.admin_id).await.unwrap();
    assert_eq!(of_admin, [], "the user is left a member");
    let stored_name = &full.file.stored_name;
    not_found(test.get_file_record(board_id, stored_name).await);

    let deleted = test.get_deleted_container(board_id).await.unwrap();
    let deleted_at = deleted.container.deleted_at;
    assert!(
        deleted_at >= Some(full.board.updated_at),
        "deleted at {deleted_at:?}, stored at {}",
        full.board.updated_at
    );
    let as_it_was = Container {
        deleted_at,
        ..full.board.clone()
    };
    assert_eq!(deleted.container, as_it_was);
    assert_eq!(deleted.deleted_by, by, "who deleted the board");
    assert_eq!(sorted_members(deleted.members), full.members);

    for block in &full.blocks {
        not_found(test.get_block(&block.id).await);
        let in_trash = test.get_deleted_block(&block.id).await.unwrap();
        let as_it_was = Block {
            deleted_at,
            ..block.clone()
        };
        assert_eq!(in_trash.block, as_it_was);
        assert_eq!(in_trash.deleted_by, by, "who deleted {}", block.title);
    }
}

#[tokio::test]
async fn delete_container_ends_sharing_category_filing_and_subscriptions() {
    let test = common::setup().await;
    let full = FullBoard::store(&test).await;
    // Before: the board is shared, filed and subscribed to.
    test.get_public_link(&full.board.id).await.expect("shared");
    let board_id = std::slice::from_ref(&full.board.id);
    assert_eq!(full.filed_by_editor(&test).await, board_id);
    let subscribed = subscribed_block_ids(&test, &full.editor_id).await;
    assert_eq!(subscribed, [full.card_id.as_str()]);

    full.delete(&test, &full.admin_id).await;
    full.assert_unshared_and_watchers(&test, &[]).await;
    assert_eq!(full.filed_by_editor(&test).await, Vec::<String>::new());
}

/// The board comes back as it was, changed only in when it was modified last: its last
/// editor stays, and so does each block on its board and its parent, the file record, path
/// included, and the memberships. Nothing of it stays in the trash.
#[tokio::test]
async fn undelete_container_brings_back_the_board_its_blocks_files_and_members() {
    let test = common::setup().await;
    let full = FullBoard::store(&test).await;
    let by = common::user(&test, "restorer").await;
    let board_id = full.board.id.as_str();
    full.delete(&test, &full.admin_id).await;
    let returned = full.restore(&test, &by).await;

    let restored = test.get_container(board_id).await.unwrap();
    assert_eq!(returned, restored, "what is returned is what is stored");
    let updated_at = restored.updated_at;
    assert!(updated_at >= full.board.updated_at, "a modification");
    let as_it_was = Container {
        updated_at,
        ..full.board.clone()
    };
    assert_eq!(restored, as_it_was);
    let mut blocks = full.blocks.clone();
    for block in &mut blocks {
        block.updated_at = updated_at;
    }
    assert_eq!(blocks_of(&test, board_id).await, blocks);
    let file = test.get_file_record(board_id, &full.file.stored_name).await;
    assert_eq!(file.unwrap(), full.file);
    assert_eq!(members_of(&test, board_id).await, full.members);

    not_found(test.get_deleted_container(board_id).await);
    for block in &full.blocks {
        not_found(test.get_deleted_block(&block.id).await);
    }
    // It is not in the trash any more, to be restored again.
    not_found(test.undelete_container(board_id, &by).await);
    assert_eq!(test.get_container(board_id).await.unwrap(), restored);
}

/// The places in the sidebars and the subscriptions to its blocks come back with the board,
/// and its public link turned off, without its token (`trash::published`).
#[tokio::test]
async fn undelete_container_brings_back_category_filing_subscriptions_and_its_link_turned_off() {
    let test = common::setup().await;
    let full = FullBoard::store(&test).await;
    full.delete(&test, &full.admin_id).await;
    full.restore(&test, &full.admin_id).await;

    test.get_block(&full.card_id).await.expect("the card");
    let link = test.get_public_link(&full.board.id).await;
    let link = link.expect("the link is back");
    assert!(!link.enabled && link.token.is_empty(), "turned off");
    let watchers = [full.admin_id.as_str(), &full.editor_id];
    full.assert_unshared_and_watchers(&test, &watchers).await;
    let board_id = std::slice::from_ref(&full.board.id);
    assert_eq!(full.filed_by_editor(&test).await, board_id);
}

/// The row of a user may be gone by the time a board comes back: their membership stays
/// behind. A user who is only deactivated still has a row: theirs comes back.
#[tokio::test]
async fn undelete_container_leaves_out_the_membership_of_a_user_who_is_gone_alone() {
    let test = common::setup().await;
    let full = FullBoard::store(&test).await;
    let board_id = full.board.id.as_str();
    // Members who made and changed nothing: the row of a user whom a board or a block
    // names cannot be deleted.
    let [leaver, deactivated] = rows::users(&test, ["leaver", "deactivated"]).await;
    save_members(&test, &[editor_of(board_id, &deactivated)]).await;
    let who_stay = members_of(&test, board_id).await;
    assert_eq!(who_stay.len(), 3, "got {who_stay:?}");
    save_members(&test, &[editor_of(board_id, &leaver)]).await;

    full.delete(&test, &full.admin_id).await;
    let deleted = test.get_deleted_container(board_id).await.unwrap();
    assert_eq!(
        sorted_user_ids(&deleted.members),
        sorted([&full.admin_id, &full.editor_id, &leaver, &deactivated]),
        "every membership is in the trash"
    );
    common::delete_user_row(&test, &leaver).await;
    let at = time_sql(1_700_000_000_000);
    let deactivate = format!("UPDATE users SET deleted_at = {at} WHERE id = '{deactivated}'");
    common::execute_raw(&test.database_connection(), &deactivate).await;
    for user in [&leaver, &deactivated] {
        not_found(test.get_user_by_id(user).await);
    }

    full.restore(&test, &full.admin_id).await;
    assert_eq!(members_of(&test, board_id).await, who_stay);
}

/// What is in the trash refers to nothing, so the row of the user who made a board can
/// go while the board is there. The board comes back all the same, as made by nobody.
#[tokio::test]
async fn undelete_container_restores_a_board_whose_creator_is_gone_as_made_by_nobody() {
    let test = common::setup().await;
    let [creator, editor] = rows::users(&test, ["creator", "editor"]).await;
    let workspace = common::workspace_of(&test, &[&creator]).await;
    let mut board = open_board(&workspace);
    let made = test.insert_container_with_admin(&mut board, &creator).await;
    made.expect("the board and its administrator are stored");
    save_members(&test, &[editor_of(&board.id, &editor)]).await;
    let mut card = new_block(&board.id, "", BlockType::Card);
    test.insert_block(&mut card, &creator).await.unwrap();
    let mut words = new_block(&board.id, &card.id, BlockType::Attachment);
    test.insert_block(&mut words, &editor).await.unwrap();

    test.delete_container(&board.id, &editor).await.unwrap();
    // Nothing that exists names the creator any more.
    common::delete_user_row(&test, &creator).await;
    let returned = test.undelete_container(&board.id, &editor).await;
    let returned = returned.expect("the board is restored though its creator is gone");
    let as_it_was = Container {
        created_by: String::new(),
        modified_by: String::new(),
        updated_at: returned.updated_at,
        ..board.clone()
    };
    assert_eq!(returned, as_it_was, "but for its creator");
    let restored = test.get_container(&board.id).await.unwrap();
    assert_eq!(returned, restored, "what is returned is what is stored");

    let card = test.get_block(&card.id).await.unwrap();
    assert_eq!(card.created_by, "", "the card of the user who is gone");
    let words = test.get_block(&words.id).await.unwrap();
    assert_eq!(
        (words.created_by, words.parent_id),
        (editor.clone(), card.id)
    );
    let members = members_of(&test, &board.id).await;
    assert_eq!(members, [editor_of(&board.id, &editor)], "not the creator");
}

/// As for a board: a block whose creator's row went while the block was in the trash
/// comes back as made by nobody.
#[tokio::test]
async fn undelete_block_restores_a_block_whose_creator_is_gone_as_made_by_nobody() {
    let (test, owner, workspace) = start().await;
    let author = common::user(&test, "author").await;
    let board_id = stored_board(&test, &workspace, &owner).await;
    let mut card = new_block(&board_id, "", BlockType::Card);
    test.insert_block(&mut card, &author).await.unwrap();
    let mut words = new_block(&board_id, &card.id, BlockType::Attachment);
    test.insert_block(&mut words, &owner).await.unwrap();

    // The card goes with the text on it. Nothing that exists names the author then.
    test.delete_block(&card.id, &owner).await.unwrap();
    common::delete_user_row(&test, &author).await;
    let in_trash = test.get_deleted_block(&card.id).await.unwrap();
    assert_eq!(in_trash.block.created_by, author, "the trash says what was");

    let returned = test.undelete_block(&card.id, &owner).await;
    let returned = returned.expect("the card is restored though its creator is gone");
    let as_it_was = Block {
        created_by: String::new(),
        modified_by: String::new(),
        updated_at: returned.updated_at,
        ..card.clone()
    };
    assert_eq!(returned, as_it_was, "but for its creator");
    let restored = test.get_block(&card.id).await.unwrap();
    assert_eq!(returned, restored, "what is returned is what is stored");
    let words = test.get_block(&words.id).await.unwrap();
    assert_eq!(words.created_by, owner, "the text's creator still exists");
}

/// A block that was deleted on its own is a deletion of its own: it does not come back
/// with the board, and it can be restored once the board is back.
#[tokio::test]
async fn a_block_deleted_before_its_board_stays_in_the_trash_when_the_board_is_restored() {
    let (test, user, workspace) = start().await;
    let board_id = stored_board(&test, &workspace, &user).await;
    let card = new_block(&board_id, "", BlockType::Card);
    let words = new_block(&board_id, &card.id, BlockType::Card);
    let checkbox = new_block(&board_id, &words.id, BlockType::Attachment);
    let mut blocks = [card, words, checkbox];
    test.insert_blocks(&mut blocks, &user).await.unwrap();
    let [card, words, checkbox] = blocks.map(|block| block.id);

    // The text goes, with the checkbox on it; then the board, with the card.
    test.delete_block(&words, &user).await.unwrap();
    test.delete_container(&board_id, &user).await.unwrap();
    // While its board is in the trash a block has nothing to come back to.
    not_found(test.undelete_block(&words, &user).await);

    test.undelete_container(&board_id, &user).await.unwrap();
    let back = common::sorted_ids(&blocks_of(&test, &board_id).await);
    assert_eq!(back, [card.as_str()], "only the card went with the board");
    for block_id in [&words, &checkbox] {
        test.get_deleted_block(block_id).await.unwrap();
    }

    let restored = test.undelete_block(&words, &user).await.unwrap();
    assert_eq!(restored.parent_id, card, "the text is back on its card");
    let back = blocks_of(&test, &board_id).await;
    let ids = common::sorted_ids(&back);
    assert_eq!(ids, sorted([&card, &words, &checkbox]));
    let on_the_text = back.iter().find(|block| block.id == checkbox);
    assert_eq!(on_the_text.expect("the checkbox").parent_id, words);
}

/// Only what is in the trash is restored: a board that exists, an identifier no board
/// has had and text that is no identifier are not found, and nothing is written.
#[tokio::test]
async fn undelete_container_of_what_is_not_in_the_trash_is_not_found_and_writes_nothing() {
    let test = common::setup().await;
    let [user, other] = rows::users(&test, ["user", "other-user"]).await;
    let workspace = common::workspace_of(&test, &[&user, &other]).await;
    let board_id = stored_board(&test, &workspace, &user).await;
    let mut card = new_block(&board_id, "", BlockType::Card);
    test.insert_block(&mut card, &user).await.unwrap();
    let board_before = test.get_container(&board_id).await.unwrap();
    let blocks_before = blocks_of(&test, &board_id).await;

    // A later modification time would show.
    tokio::time::sleep(Duration::from_millis(5)).await;
    not_found(test.undelete_container(&board_id, &other).await);
    let board_after = test.get_container(&board_id).await.unwrap();
    assert_eq!(board_after, board_before, "the board is as it was");
    assert_eq!(blocks_of(&test, &board_id).await, blocks_before);

    for unknown in of_nothing() {
        not_found(test.delete_container(&unknown, &user).await);
        not_found(test.undelete_container(&unknown, &user).await);
        not_found(test.get_container(&unknown).await);
        not_found(test.get_deleted_container(&unknown).await);
    }
    let boards = boards_seen(&test, (&user, &workspace), PublicContainers::Include).await;
    assert_eq!(sorted_board_ids(&boards), [board_id.as_str()]);
}

/// Purged is what was deleted before the cutoff: a board with its blocks, those deleted
/// on their own before it too, and the file records of the board, handed back whole, for
/// nothing else says where those files are. What is newer comes back, with its files.
#[tokio::test]
async fn purge_trash_removes_an_old_deleted_board_with_its_blocks_and_keeps_newer_trash() {
    let (test, user, workspace) = start().await;
    let (old, old_card, old_text) = board_with_card_and_text(&test, &workspace, &user).await;
    let (newer, newer_card, newer_text) = board_with_card_and_text(&test, &workspace, &user).await;
    let (kept, ..) = board_with_card_and_text(&test, &workspace, &user).await;
    let mut of_old = vec![file_of(&old, "7a.png"), file_of(&old, "7b.png")];
    of_old.sort_by(|a, b| a.id.cmp(&b.id));
    let of_others = [file_of(&newer, "7a.png"), file_of(&kept, "7a.png")];
    for file in of_old.iter().chain(&of_others) {
        test.save_file_record(file).await.unwrap();
    }

    // One block on its own, then its board with the other.
    test.delete_block(&old_text, &user).await.unwrap();
    test.delete_container(&old, &user).await.unwrap();
    let cutoff = deleted_at(&test, &old).await + 1;
    delete_later(&test, &newer, &user).await;

    let purged = test.purge_trash(cutoff).await.unwrap();
    let Purged {
        records,
        mut files,
        zeroed_blob_paths,
    } = purged;
    files.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(records, 3, "the old board and its two blocks");
    assert_eq!(files, of_old, "as they were stored");
    assert!(zeroed_blob_paths.is_empty(), "none of these has a blob");
    not_found(test.get_deleted_container(&old).await);
    for block_id in [&old_card, &old_text] {
        not_found(test.get_deleted_block(block_id).await);
    }
    not_found(test.undelete_container(&old, &user).await);

    test.undelete_container(&newer, &user).await.unwrap();
    let back = common::sorted_ids(&blocks_of(&test, &newer).await);
    assert_eq!(back, sorted([&newer_card, &newer_text]));
    for file in &of_others {
        let stored = test.get_file_record(&file.container_id, &file.stored_name);
        assert_eq!(&stored.await.unwrap(), file, "as it was stored");
    }
    let again = test.purge_trash(cutoff).await.unwrap();
    assert_eq!(again, common::purged_without_files(0), "nothing twice");
}

/// The cutoff itself is not old: what was deleted at that very millisecond stays.
#[tokio::test]
async fn purge_trash_keeps_what_was_deleted_at_the_cutoff_or_later() {
    let (test, user, workspace) = start().await;
    let (kept, kept_card, lone_text) = board_with_card_and_text(&test, &workspace, &user).await;
    let (board_id, card, words) = board_with_card_and_text(&test, &workspace, &user).await;

    // A block deleted on its own on a board that stays, and a board deleted whole.
    test.delete_block(&lone_text, &user).await.unwrap();
    let lone = test.get_deleted_block(&lone_text).await.unwrap().block;
    let lone_deleted_at = lone.deleted_at.expect("deletion time");
    test.delete_container(&board_id, &user).await.unwrap();
    let cutoff = lone_deleted_at.min(deleted_at(&test, &board_id).await);

    let purged = test.purge_trash(cutoff).await.unwrap();
    assert_eq!(purged, common::purged_without_files(0), "at {cutoff}");
    let restored = test.undelete_block(&lone_text, &user).await.unwrap();
    assert_eq!(restored.parent_id, kept_card, "back on its card");
    test.undelete_container(&board_id, &user).await.unwrap();
    for (board, blocks) in [
        (&kept, sorted([&kept_card, &lone_text])),
        (&board_id, sorted([&card, &words])),
    ] {
        assert_eq!(common::sorted_ids(&blocks_of(&test, board).await), blocks);
    }
}

/// A built-in template is removed past the trash. A block of it that was deleted before
/// has nothing to come back to, and goes with the next purge however new it is.
#[tokio::test]
async fn purge_trash_removes_deleted_blocks_of_a_board_that_is_gone_for_good() {
    let (test, user, workspace) = start().await;
    let mut template = Container {
        is_template: true,
        ..open_board(&workspace)
    };
    test.insert_container(&mut template, "").await.unwrap();
    let mut orphan = new_block(&template.id, "", BlockType::Card);
    test.insert_block(&mut orphan, "").await.unwrap();
    let (_, _, kept_text) = board_with_card_and_text(&test, &workspace, &user).await;
    for block_id in [&orphan.id, &kept_text] {
        test.delete_block(block_id, &user).await.unwrap();
    }
    test.remove_builtin_templates().await.unwrap();
    let still = test.get_deleted_block(&orphan.id).await;
    still.expect("the card is still in the trash");

    // Nothing is older than the beginning of time.
    let purged = test.purge_trash(0).await.unwrap();
    assert_eq!(purged, common::purged_without_files(1), "the orphan alone");
    not_found(test.get_deleted_block(&orphan.id).await);
    let restored = test.undelete_block(&kept_text, &user).await;
    restored.expect("a deleted block of a board that exists stays");
}

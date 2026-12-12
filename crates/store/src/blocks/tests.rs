//! Unit tests of [`super`].

use super::*;

fn block(id: &str, parent_id: &str) -> Block {
    Block {
        id: id.to_owned(),
        parent_id: parent_id.to_owned(),
        ..Block::default()
    }
}

fn ids(blocks: &[Block]) -> Vec<&str> {
    parents_first(blocks)
        .into_iter()
        .map(|index| blocks[index].id.as_str())
        .collect()
}

#[test]
fn the_listed_columns_are_where_the_list_reads_them() {
    let columns: Vec<&str> = LISTED_BLOCK_COLUMNS.split(", ").map(str::trim).collect();
    let block_columns = BLOCK_COLUMNS.split(", ").count();
    assert_eq!(columns[block_columns - 1], "NULL", "the body is not read");
    assert_eq!(columns[LISTED_HAS_BODY], "body IS NOT NULL");
    assert_eq!(columns[LISTED_TASKS_TOTAL], "body_tasks_total");
    assert_eq!(columns[LISTED_TASKS_DONE], "body_tasks_done");
    assert_eq!(columns.len(), LISTED_TASKS_DONE + 1);
    assert_eq!(LISTED_LAST_COMMENT_AT, columns.len(), "read after them");
    // The text, then the first image identifier, right after the last comment's time.
    assert_eq!(
        PREVIEW_COLUMNS,
        "SUBSTR(body_text, 1, 201), body_first_image"
    );
    assert_eq!(LISTED_BODY_TEXT, LISTED_LAST_COMMENT_AT + 1);
    assert_eq!(LISTED_FIRST_IMAGE, LISTED_BODY_TEXT + 1);
}

#[test]
fn edited_at_is_the_column_after_the_block_columns() {
    assert_eq!(BLOCK_COLUMNS.split(", ").count(), EDITED_AT);
    let read_columns = [BLOCK_COLUMNS, ", ", EDITED_AT_COLUMN].concat();
    assert!(read_columns.ends_with(EDITED_AT_COLUMN));
}

#[test]
fn parents_come_before_their_children_whatever_the_given_order() {
    let blocks = [
        block("text", "card"),
        block("reply", "comment"),
        block("comment", "card"),
        block("card", ""),
        block("view", "elsewhere"),
    ];
    assert_eq!(
        ids(&blocks),
        ["card", "view", "text", "comment", "reply"],
        "what waits for nothing keeps its place; children follow their parents"
    );
}

#[test]
fn blocks_in_a_cycle_of_parents_come_last_as_given() {
    let blocks = [
        block("a", "b"),
        block("b", "a"),
        block("own", "own"),
        block("top", ""),
    ];
    assert_eq!(ids(&blocks), ["own", "top", "a", "b"]);
}

/// The kinds a list of SQL literals names, such as `('card', 'page')`: the text
/// between each pair of quotes, in no order.
fn kinds_of(list: &str) -> std::collections::BTreeSet<&str> {
    list.split('\'').skip(1).step_by(2).collect()
}

#[test]
fn the_lists_of_block_kinds_are_the_index_s_and_the_model_s() {
    // The planner takes the partial index for a query whose kinds it covers, whatever
    // their order or the baseline's spacing.
    let baseline = include_str!("../../schema/postgres/0001_baseline.sql");
    let index = baseline
        .split(';')
        .find(|statement| statement.contains("CREATE INDEX blocks_container_titled_updated_at_idx"))
        .expect("the baseline makes the index of titled blocks");
    let (_, predicate) = index.split_once("WHERE").expect("the index is partial");
    assert_eq!(kinds_of(predicate), kinds_of(TITLED_BLOCK_TYPES_SQL));
    let with_room = fvoci_model::BlockType::WITH_ROOM
        .iter()
        .map(|kind| kind.as_str())
        .collect();
    assert_eq!(kinds_of(DOCUMENT_BLOCK_TYPES_SQL), with_room);
}

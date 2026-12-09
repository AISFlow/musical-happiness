use super::*;

#[test]
fn the_count_of_the_columns_is_the_columns() {
    assert_eq!(
        CONTAINER_COLUMNS.split(',').count(),
        CONTAINER_COLUMN_COUNT,
        "{CONTAINER_COLUMNS}"
    );
    assert_eq!(
        CONTAINER_SELECT_B.split(',').count(),
        CONTAINER_COLUMN_COUNT,
        "{CONTAINER_SELECT_B}"
    );
}

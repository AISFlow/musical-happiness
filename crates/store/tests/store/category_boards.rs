//! Integration tests for filing, moving, reordering, and hiding boards within sidebar
//! categories. Every identifier is generated, and referenced users, workspaces, categories,
//! and boards are stored first.

use fvoci_model::{CategoryContainerMetadata, new_id};
use fvoci_store::StoreError;

use crate::calls::{exact_not_found, not_found};
use crate::categories::{HIDE, SHOW, Sidebar, hidden, ids, visible};
use crate::common;

impl Sidebar {
    /// The boards of the category, in display order.
    async fn boards_of(&self, category_id: &str) -> Vec<CategoryContainerMetadata> {
        let listed = self.listed().await.into_iter();
        let mut listed = listed.filter(|(category, _)| category.id == category_id);
        listed.next().expect("the category is listed").1
    }

    /// Asserts that the category shows these boards, in this order.
    async fn shows(&self, category_id: &str, boards: &[&str], what: &str) {
        let shown = self.boards_of(category_id).await.into_iter();
        let shown: Vec<String> = shown.map(|board| board.container_id).collect();
        assert_eq!(shown, boards, "{what}");
    }
}

/// The boards, sorted by identifier.
fn sorted(mut boards: Vec<CategoryContainerMetadata>) -> Vec<CategoryContainerMetadata> {
    boards.sort_by(|one, other| one.container_id.cmp(&other.container_id));
    boards
}

/// Listing a user's categories together with the boards filed in each.
#[tokio::test]
async fn get_user_category_containers() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let first = sidebar.custom("Category 1").await;
    let second = sidebar.custom("Category 2").await;
    let third = sidebar.custom("Category 3").await;
    let [one, two, three] = sidebar.boards().await;
    sidebar.file(&first, &[&one]).await;
    sidebar.file(&first, &[&two]).await;
    sidebar.file(&second, &[&three]).await;
    assert_eq!(sidebar.listed().await.len(), 3, "the empty one too");
    let of_first = sorted(sidebar.boards_of(&first).await);
    assert_eq!(of_first, sorted(vec![visible(&one), visible(&two)]));
    assert_eq!(sidebar.boards_of(&second).await, [visible(&three)]);
    assert_eq!(sidebar.boards_of(&third).await, []);
    let nobody = Sidebar::of(&test, &new_id(), &new_id());
    assert_eq!(nobody.listed().await, [], "an unknown user has none");
}

/// Filing a board in a category and filing it again.
#[tokio::test]
async fn add_update_category_container() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let [one, two, three, four, five] = sidebar.boards().await;
    let category = sidebar.custom("Category").await;
    let mut filed = Vec::new();
    for (boards, new, what) in [
        (&[&*one, &two][..], &[&*one, &two][..], "two boards"),
        (&[&three], &[&three], "a third"),
        (&[], &[], "none"),
        (&[&four, &four], &[&four], "one that is named twice"),
        (&[&one, &two], &[], "two that are there already"),
        (&[&one, &five], &[&five], "a known and a new one"),
    ] {
        sidebar.file(&category, boards).await;
        filed.extend(new.iter().map(|board| visible(board)));
        assert_eq!(sidebar.listed().await.len(), 1, "{what}");
        let shown = sorted(sidebar.boards_of(&category).await);
        assert_eq!(shown, sorted(filed.clone()), "{what}");
    }
}

/// Setting whether a board shows in its category.
#[tokio::test]
async fn hide_a_container() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let [board] = sidebar.boards().await;
    let category = sidebar.custom("Category").await;
    sidebar.file(&category, &[&board]).await;
    for (update, expected) in [(SHOW, visible(&board)), (HIDE, hidden(&board))] {
        let put = sidebar.put(&category, &board, &update).await;
        put.expect("the board is hidden or shown");
        assert_eq!(sidebar.boards_of(&category).await, [expected]);
    }
}

/// Where boards land when they are added, reordered and moved, and what a move keeps.
#[tokio::test]
async fn sort_orders_of_added_reordered_and_moved_boards() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let others = sidebar.of_another("someone-else").await;
    let [a, b] = [sidebar.custom("a").await, sidebar.custom("b").await];
    let elsewhere = others.custom("elsewhere").await;
    let [one, two, three, four, theirs] = sidebar.boards().await;

    // An identifier that names no board of the category is ignored and comes back with
    // the rest; the place it would have taken stays empty.
    sidebar.file(&a, &[&one, &two, &three]).await;
    let order = ids(&[&three, &new_id(), &one, &two]);
    let echoed = test.reorder_category_containers(&a, order.clone()).await;
    assert_eq!(echoed.expect("reordered"), order, "as it was given");
    sidebar
        .shows(&a, &[&three, &one, &two], "as asked for")
        .await;

    // SQL-like non-UUID text is refused before the reorder statement runs.
    let spliced = "x' THEN 5 ELSE 5 END --";
    let order = ids(&[&two, spliced, &one, &three]);
    let refused = test.reorder_category_containers(&a, order).await;
    assert!(
        matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == spliced),
        "got {refused:?}"
    );
    sidebar.shows(&a, &[&three, &one, &two], "refused").await;

    // A board added later sorts before the reordered ones.
    sidebar.file(&a, &[&four]).await;
    let boards = [&*four, &three, &one, &two];
    sidebar.shows(&a, &boards, "a new board comes first").await;

    // A board moved to another category keeps its hidden flag and its sort order.
    let hide = sidebar.put(&a, &two, &HIDE).await;
    hide.expect("the board is hidden");
    sidebar.file(&b, &[&two, &one, &two]).await;
    sidebar.shows(&a, &[&four, &three], "two have left").await;
    let moved = [visible(&one), hidden(&two)];
    assert_eq!(sidebar.boards_of(&b).await, moved, "they are as they were");

    // Another user's category is none of the user's: nothing moves or shows.
    not_found(others.put(&b, &two, &SHOW).await);
    assert_eq!(sidebar.boards_of(&b).await, moved, "still hidden");

    // Rows are unique per user and board, so another user may hold the same board in a
    // category of their own.
    others.file(&elsewhere, &[&one]).await;
    sidebar.shows(&b, &[&one, &two], "one's own place").await;

    // A category lists the rows of every user: a board that another user puts into this
    // category shows up in it.
    others.file(&b, &[&theirs]).await;
    let boards = [&*theirs, &one, &two];
    sidebar.shows(&b, &boards, "the other user's as well").await;

    // An empty order changes nothing.
    let echoed = test.reorder_category_containers(&b, Vec::new()).await;
    assert_eq!(echoed.expect("an empty order"), [""; 0]);
    sidebar.shows(&b, &boards, "nothing moved").await;
}

/// A board of the category that a new order leaves out keeps its sort order.
#[tokio::test]
async fn reorder_category_containers_keeps_the_sort_order_of_unlisted_boards() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let category = sidebar.custom("Category").await;
    let [x, y, z] = sidebar.boards().await;
    sidebar.file(&category, &[&x, &y, &z]).await;
    let reorder = async |order: &[&str]| {
        let ordered = test.reorder_category_containers(&category, ids(order));
        ordered.await.expect("ordered");
    };
    reorder(&[&x, &y, &z]).await;
    sidebar
        .shows(&category, &[&x, &y, &z], "as asked for")
        .await;
    // The boards have the sort orders 10, 11 and 12. An order that names the first two
    // gives them 10 and 11 again, and the third stays behind them.
    reorder(&[&y, &x]).await;
    sidebar
        .shows(&category, &[&y, &x, &z], "z stays last")
        .await;
    // The numbering starts over at 10 with every order, so a board that is left out may
    // come to share its sort order with one that is named: here `y`, which keeps 10,
    // with `z`. The two come before `x`, in no particular order.
    reorder(&[&z, &x]).await;
    let mut boards = sidebar.boards_of(&category).await;
    assert_eq!(boards.pop(), Some(visible(&x)), "with sort order 11");
    let first_two = sorted(vec![visible(&y), visible(&z)]);
    assert_eq!(sorted(boards), first_two, "with sort order 10");
}

/// Deleting a category removes it, and the boards filed under it are filed under nothing:
/// no category lists them until they are filed again, which files them as new.
#[tokio::test]
async fn deleting_a_category_files_its_boards_under_nothing() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let doomed = sidebar.custom("doomed").await;
    let kept = sidebar.custom("kept").await;
    let [one, two, three] = sidebar.boards().await;
    sidebar.file(&doomed, &[&one, &two]).await;
    sidebar.file(&kept, &[&three]).await;
    let hide = sidebar.put(&doomed, &one, &HIDE).await;
    hide.expect("the board is hidden");
    sidebar.delete(&doomed).await;
    exact_not_found(test.get_category(&doomed).await);
    assert_eq!(sidebar.filed().await, [(kept.clone(), three.clone())]);
    assert_eq!(sidebar.listed().await.len(), 1, "the one that stays");
    for board in [&one, &two] {
        let board = test.get_container(board).await;
        board.expect("a board outlives its category");
    }
    // A board that moves between categories keeps its hidden flag. This one comes back
    // visible: it was filed under nothing, and is filed as new.
    sidebar.file(&kept, &[&one]).await;
    let boards = sorted(sidebar.boards_of(&kept).await);
    assert_eq!(boards, sorted(vec![visible(&one), visible(&three)]));
}

/// Deleting a category that is another user's, or in another workspace, or that does not
/// exist succeeds and changes nothing: the category stays, with its boards filed as they
/// were.
#[tokio::test]
async fn deleting_a_category_of_another_user_or_workspace_changes_nothing() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let category = sidebar.custom("Category").await;
    let [one, two] = sidebar.boards().await;
    sidebar.file(&category, &[&one, &two]).await;
    // Sort orders of their own, so that the listing has one order.
    let ordered = test.reorder_category_containers(&category, ids(&[&two, &one]));
    ordered.await.expect("the boards are ordered");
    let hide = sidebar.put(&category, &two, &HIDE).await;
    hide.expect("the board is hidden");
    let before = sidebar.listed().await;
    assert_eq!(before[0].1, [hidden(&two), visible(&one)], "as filed");

    let another_workspace = common::workspace(&test).await;
    let elsewhere = Sidebar::of(&test, &sidebar.user, &another_workspace);
    let another_user = sidebar.of_another("someone-else").await;
    another_user.delete(&category).await;
    assert_eq!(sidebar.listed().await, before, "another user");
    elsewhere.delete(&category).await;
    assert_eq!(sidebar.listed().await, before, "another workspace");
    sidebar.delete(&new_id()).await;
    assert_eq!(sidebar.listed().await, before, "no such category");
}

/// A filing requires an existing user, board, and category: if any of the three is
/// missing, nothing in the call is stored.
#[tokio::test]
async fn a_filing_needs_its_user_its_category_and_its_board() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let category = sidebar.custom("Category").await;
    let [filed, board] = sidebar.boards().await;
    sidebar.file(&category, &[&filed]).await;
    let nothing = new_id();
    for (user, into, boards, what) in [
        (&nothing, &category, ids(&[&board]), "no such user"),
        (&sidebar.user, &nothing, ids(&[&board]), "no such category"),
        (
            &sidebar.user,
            &category,
            ids(&[&board, &nothing]),
            "no such board",
        ),
    ] {
        let refused = test.add_update_category_container(user, into, &boards);
        let refused = refused.await;
        let is_refused = matches!(refused, Err(StoreError::NotFound(_)));
        assert!(is_refused, "{what}: got {refused:?}");
        let shown = sidebar.boards_of(&category).await;
        assert_eq!(shown, [visible(&filed)], "{what}: nothing is filed");
    }
}

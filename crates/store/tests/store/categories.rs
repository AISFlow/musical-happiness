//! Integration tests for sidebar category storage, ordering, changes, and deletion.
//! Every identifier is generated, and the user, workspace, and boards referenced by a
//! category are stored first.

use fvoci_model::{
    Category, CategoryContainerMetadata, CategoryContainerUpdate, CategoryPatch, CategoryType,
    new_id,
};
use fvoci_store::categories::CategoryPatchOutcome;
use fvoci_store::testing::time_sql;
use fvoci_store::{Store, StoreError};

use crate::calls::{exact_not_found, not_found, run};
use crate::common;

/// Owned identifiers from borrowed ones.
pub(crate) fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|&id| id.to_owned()).collect()
}

/// A board as it is filed and shown.
pub(crate) fn visible(board_id: &str) -> CategoryContainerMetadata {
    CategoryContainerMetadata {
        container_id: board_id.to_owned(),
        hidden: false,
    }
}

/// A board that is hidden where it is filed.
pub(crate) fn hidden(board_id: &str) -> CategoryContainerMetadata {
    CategoryContainerMetadata {
        hidden: true,
        ..visible(board_id)
    }
}

/// Hides a board where it is filed, or shows it.
pub(crate) const HIDE: CategoryContainerUpdate = CategoryContainerUpdate {
    index: None,
    hidden: Some(true),
};
pub(crate) const SHOW: CategoryContainerUpdate = CategoryContainerUpdate {
    index: None,
    hidden: Some(false),
};

/// The sidebar of a user in a workspace.
pub(crate) struct Sidebar {
    pub(crate) store: Store,
    pub(crate) user: String,
    pub(crate) workspace: String,
}

impl Sidebar {
    /// Stores a user and a workspace.
    pub(crate) async fn start(store: &Store) -> Self {
        let user = common::user(store, "user").await;
        let workspace = common::workspace(store).await;
        Self::of(store, &user, &workspace)
    }

    pub(crate) fn of(store: &Store, user_id: &str, workspace_id: &str) -> Self {
        Self {
            store: store.clone(),
            user: user_id.to_owned(),
            workspace: workspace_id.to_owned(),
        }
    }

    /// The sidebar of somebody else in the same workspace.
    pub(crate) async fn of_another(&self, name: &str) -> Self {
        let user = common::user(&self.store, name).await;
        Self::of(&self.store, &user, &self.workspace)
    }

    fn new_category(&self, name: &str, category_type: CategoryType) -> Category {
        Category {
            id: new_id(),
            name: name.to_owned(),
            user_id: self.user.clone(),
            workspace_id: self.workspace.clone(),
            created_at: 1000,
            updated_at: 1000,
            category_type,
            ..Category::default()
        }
    }

    /// Stores a category and returns it as it is stored.
    async fn stored(&self, category: &Category) -> Category {
        let created = self.store.create_category(category).await;
        created.expect("the category is created");
        self.category(&category.id).await
    }

    /// Stores a custom category: its identifier.
    pub(crate) async fn custom(&self, name: &str) -> String {
        let category = self.new_category(name, CategoryType::Custom);
        self.stored(&category).await.id
    }

    /// Stores the category that boards go to by default: its identifier.
    pub(crate) async fn default(&self) -> String {
        let category = self.new_category("Default", CategoryType::System);
        self.stored(&category).await.id
    }

    async fn category(&self, category_id: &str) -> Category {
        let found = self.store.get_category(category_id).await;
        found.expect("the category is found")
    }

    /// Stores `N` open boards of the workspace: their identifiers.
    pub(crate) async fn boards<const N: usize>(&self) -> [String; N] {
        let (store, workspace, user) = (&self.store, &self.workspace, &self.user);
        let boards = common::create_test_boards(store, workspace, user, N).await;
        let ids: Vec<String> = boards.into_iter().map(|board| board.id).collect();
        ids.try_into().expect("as many as were asked for")
    }

    /// Files the boards in the category.
    pub(crate) async fn file(&self, category_id: &str, boards: &[&str]) {
        let (user, boards) = (&self.user, ids(boards));
        let filed = self
            .store
            .add_update_category_container(user, category_id, &boards);
        filed.await.expect("the boards are filed");
    }

    /// Files a board in the category, hides it there or shows it, as the update says.
    pub(crate) async fn put(
        &self,
        category_id: &str,
        board_id: &str,
        update: &CategoryContainerUpdate,
    ) -> Result<(), StoreError> {
        let (user, workspace) = (&self.user, &self.workspace);
        let put = self
            .store
            .put_category_container(user, workspace, category_id, board_id, update);
        put.await.map(drop)
    }

    /// The categories in the order of the sidebar, each with its boards.
    pub(crate) async fn listed(&self) -> Vec<(Category, Vec<CategoryContainerMetadata>)> {
        let listed = self
            .store
            .get_user_category_containers(&self.user, &self.workspace);
        let listed = listed.await.expect("the categories are listed").into_iter();
        listed
            .map(|one| (one.category, one.container_metadata))
            .collect()
    }

    /// The categories without their boards, as `(identifier, sort order)`.
    async fn order(&self) -> Vec<(String, i64)> {
        let listed = self.store.get_user_categories(&self.user, &self.workspace);
        let listed = listed.await.expect("the categories are listed").into_iter();
        listed.map(|one| (one.id, one.sort_order)).collect()
    }

    /// Every board that is filed: its category and itself, in the order of the sidebar.
    pub(crate) async fn filed(&self) -> Vec<(String, String)> {
        let listed = self.listed().await.into_iter();
        let filed = listed.flat_map(|(category, boards)| {
            let boards = boards.into_iter().map(|board| board.container_id);
            boards.map(move |board| (category.id.clone(), board))
        });
        filed.collect()
    }

    async fn rename(
        &self,
        category_id: &str,
        name: Option<&str>,
    ) -> Result<CategoryPatchOutcome, StoreError> {
        let patch = CategoryPatch {
            name: name.map(str::to_owned),
        };
        let (user, workspace) = (&self.user, &self.workspace);
        let patched = self
            .store
            .patch_category(workspace, category_id, user, &patch);
        patched.await
    }

    pub(crate) async fn delete(&self, category_id: &str) {
        let (user, workspace) = (&self.user, &self.workspace);
        let deleted = self.store.delete_category(category_id, user, workspace);
        deleted.await.expect("deleting succeeds, if only nothing");
    }

    async fn reorder(&self, order: &[&str]) -> Result<Vec<String>, StoreError> {
        let (user, workspace) = (&self.user, &self.workspace);
        self.store
            .reorder_categories(user, workspace, ids(order))
            .await
    }
}

/// Creating, listing and fetching categories, two of one name among them, and looking up
/// missing ones, whose error names what was asked for.
#[tokio::test]
async fn get_create_category() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    for name in ["Category 1", "Category 2", "Category 2"] {
        let category = sidebar.new_category(name, CategoryType::Custom);
        let created = sidebar.stored(&category).await;
        let expected = Category {
            sort_order: created.sort_order,
            ..category
        };
        assert_eq!(created, expected);
    }
    assert_eq!(sidebar.listed().await.len(), 3, "a name may come twice");
    // Text that is not a UUID identifier names no category either.
    for missing in [&*new_id(), "nonexistent"] {
        let error = test.get_category(missing).await;
        let error = error.expect_err("there is no such category");
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
        let named = format!("{{category ID={missing}}} not found");
        assert_eq!(error.to_string(), named);
    }
}

/// Changing a category: its name as the patch names it, or leaving it unchanged when empty.
#[tokio::test]
async fn patch_category() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let id = sidebar.custom("Category 1").await;
    let changed = sidebar.rename(&id, Some(" Category 1 New ")).await;
    let stored = sidebar.category(&id).await;
    assert_eq!(stored.name, "Category 1 New", "the new name, trimmed");
    let updated = CategoryPatchOutcome::Updated(stored.clone());
    assert_eq!(changed.expect("changed"), updated, "what is stored");
    // An empty patch or identical trimmed name skips UPDATE and returns Unchanged.
    for name in [None, Some("  Category 1 New  ")] {
        let outcome = sidebar.rename(&id, name).await.expect("a no-op");
        assert_eq!(outcome, CategoryPatchOutcome::Unchanged(stored.clone()));
    }
    assert_eq!(sidebar.category(&id).await, stored, "nothing is updated");
}

/// Reordering the categories of a user: the latest comes first, until an order is given,
/// and an identifier of nothing in it is ignored.
#[tokio::test]
async fn reorder_categories() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let mut created = Vec::new();
    for name in ["Category 1", "Category 2", "Category 3"] {
        created.push(sidebar.custom(name).await);
    }
    let [first, second, third] = &created[..] else {
        panic!("three categories");
    };
    let shown = async || {
        let order = sidebar.order().await.into_iter();
        order.map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!(shown().await, ids(&[third, second, first]), "latest first");
    let unknown = new_id();
    for (order, expected) in [
        (&[&**second, third, first][..], [second, third, first]),
        (&[first, second, third, &unknown], [first, second, third]),
    ] {
        sidebar.reorder(order).await.expect("reordered");
        assert_eq!(shown().await, expected.map(String::clone), "as asked for");
    }
}

/// The sort-order arithmetic of creating and reordering, and which rows each statement
/// reaches.
#[tokio::test]
async fn sort_orders_of_created_and_reordered_categories() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let others = sidebar.of_another("other").await;
    let other = others.custom("another user's").await;
    // A new category is bumped together with the ones that were there before it.
    let a = sidebar.custom("a").await;
    assert_eq!(sidebar.order().await, [(a.clone(), 10)]);
    let b = Category {
        sort_order: 70,
        ..sidebar.new_category("b", CategoryType::Custom)
    };
    let b = sidebar.stored(&b).await.id;
    assert_eq!(sidebar.order().await, [(a.clone(), 20), (b.clone(), 80)]);
    assert_eq!(others.order().await, [(other.clone(), 10)], "out of reach");

    // A deleted category is gone. An order that still names it leaves its place empty.
    sidebar.delete(&a).await;
    let c = sidebar.custom("c").await;
    assert_eq!(sidebar.order().await, [(c.clone(), 10), (b.clone(), 90)]);
    let order = [&*b, &a, &c, &other];
    let echoed = sidebar.reorder(&order).await.expect("reordered");
    assert_eq!(echoed, order, "the order comes back as it was given");
    let ordered = [(b, 10), (c, 30)];
    assert_eq!(sidebar.order().await, ordered, "b is first, c is third");
    exact_not_found(test.get_category(&a).await);
    assert_eq!(others.order().await, [(other, 10)], "out of reach");

    // An empty order changes nothing.
    let echoed = sidebar.reorder(&[]).await.expect("an empty order");
    assert_eq!(echoed, [""; 0]);
    assert_eq!(sidebar.order().await, ordered);
}

/// Category reorder statements bind identifiers as data parameters, and non-UUID text is
/// refused before the statement runs.
#[tokio::test]
async fn reorder_categories_treats_identifiers_as_data() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let first = sidebar.custom("first").await;
    let second = sidebar.custom("second").await;
    let created = [(second.clone(), 10), (first.clone(), 20)];
    // Spliced into `CASE id WHEN '<id>' THEN <n> ...`, the first entry would move every
    // category of the user to position 5.
    let spliced = "x' THEN 5 ELSE 5 END --";
    let refused = sidebar.reorder(&[spliced, &first, &second]).await;
    assert!(
        matches!(&refused, Err(StoreError::InvalidId(refused)) if refused == spliced),
        "got {refused:?}"
    );
    assert_eq!(sidebar.order().await, created, "nothing moved");
    // An identifier with nothing behind it takes the first place with it.
    let reordered = sidebar.reorder(&[&new_id(), &first, &second]).await;
    reordered.expect("an identifier that names no category");
    assert_eq!(sidebar.order().await, [(first, 20), (second, 30)]);
}

/// A patch writes the name and the modification time, and nothing else; a system category
/// keeps its name. Another user, another workspace and an identifier of nothing find no
/// category, and change none.
#[tokio::test]
async fn patch_category_leaves_other_members_and_rows_alone() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let elsewhere = common::workspace(&test).await;
    let elsewhere = Sidebar::of(&test, &sidebar.user, &elsewhere);
    let id = sidebar.custom("Boards").await;
    let created = sidebar.category(&id).await;
    let renamed = Some("Renamed");
    not_found(sidebar.of_another("other").await.rename(&id, renamed).await);
    not_found(elsewhere.rename(&id, renamed).await);
    not_found(sidebar.rename(&new_id(), renamed).await);
    assert_eq!(sidebar.category(&id).await, created, "none changed it");

    let changed = sidebar.rename(&id, renamed).await.expect("changed");
    let changed = changed.into_category();
    let expected = Category {
        name: "Renamed".to_owned(),
        updated_at: changed.updated_at,
        ..created
    };
    assert_eq!(changed, expected, "the name and when it changed");

    let system = elsewhere.default().await;
    let before = elsewhere.category(&system).await;
    let kept = elsewhere.rename(&system, renamed).await.expect("answered");
    assert_eq!(kept, CategoryPatchOutcome::Unchanged(before));
}

/// A deleted category is gone: it is not found and not listed, changing it finds nothing,
/// and deleting it again succeeds and brings nothing back.
#[tokio::test]
async fn a_category_is_deleted_once() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let id = sidebar.default().await;
    for _ in 0..2 {
        sidebar.delete(&id).await;
        let gone = test.get_category(&id).await;
        assert!(matches!(gone, Err(StoreError::NotFound(_))), "got {gone:?}");
        assert_eq!(sidebar.order().await, []);
        assert_eq!(sidebar.listed().await, []);
        not_found(sidebar.rename(&id, Some("Renamed again")).await);
    }
}

/// A category belongs to an existing user in an existing workspace: without either, it is
/// not stored.
#[tokio::test]
async fn a_category_of_a_user_or_a_workspace_that_does_not_exist_is_refused() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    sidebar.custom("Boards").await;
    let before = sidebar.listed().await;
    for nowhere in [
        Sidebar::of(&test, &new_id(), &sidebar.workspace),
        Sidebar::of(&test, &sidebar.user, &new_id()),
    ] {
        let category = nowhere.new_category("Boards", CategoryType::Custom);
        let refused = test.create_category(&category).await;
        let refused = refused.expect_err("it refers to nothing");
        let is_refused = common::refused_over_a_foreign_key(&refused);
        assert!(is_refused, "got {refused:?}");
        exact_not_found(test.get_category(&category.id).await);
    }
    assert_eq!(sidebar.listed().await, before, "nothing changed");
}

/// Rows inserted with column defaults read back with sort order zero, and
/// boards filed under them default to visible. (A type is not among what may be left out,
/// and is one of the two the schema knows: the schema tests have the refusals.)
#[tokio::test]
async fn categories_written_by_others() {
    let test = common::setup().await;
    let sidebar = Sidebar::start(&test).await;
    let (user, workspace, at) = (&sidebar.user, &sidebar.workspace, time_sql(1));
    let [board] = sidebar.boards().await;
    let [custom, system, filing] = [new_id(), new_id(), new_id()];
    let of = format!("'{user}', '{workspace}', {at}, {at}");
    for insert in [
        format!(
            "INSERT INTO categories (id, name, user_id, workspace_id, created_at, updated_at, \
             type) VALUES ('{custom}', 'A', {of}, 'custom'), ('{system}', 'B', {of}, 'system')"
        ),
        format!(
            "INSERT INTO category_containers (id, user_id, category_id, container_id, \
             created_at, updated_at) VALUES ('{filing}', '{user}', '{custom}', '{board}', \
             {at}, {at})"
        ),
    ] {
        run(&test, insert).await;
    }
    let mut listed = sidebar.listed().await;
    listed.sort_by(|(one, _), (other, _)| one.name.cmp(&other.name));
    let [(a, of_a), (b, of_b)] = &listed[..] else {
        panic!("two categories: {listed:?}");
    };
    for (category, id, category_type) in [
        (a, custom, CategoryType::Custom),
        (b, system, CategoryType::System),
    ] {
        let read = (&category.id, category.category_type);
        assert_eq!(read, (&id, category_type));
        assert_eq!((category.sort_order, category.deleted_at), (0, None));
        assert_eq!(sidebar.category(&id).await, *category, "read on its own");
    }
    assert_eq!((&of_a[..], &of_b[..]), (&[visible(&board)][..], &[][..]));
}

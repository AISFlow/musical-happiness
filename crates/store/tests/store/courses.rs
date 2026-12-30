//! Store tests for courses: chapter/unit hierarchy, fractional ordering, moves, trash
//! and restore, independent chapter (200) and unit (2,000) limits, and concurrent writes.

use fvoci_model::{
    Block, BlockError, BlockType, Body, CHAPTERS_PER_COURSE, Container, ContainerKind,
    ContainerVisibility, CourseLimits, NewUnit, UNITS_PER_COURSE, UnitKind, UnitMove, UnitNode,
    new_id,
};
use fvoci_store::{Store, StoreError, Written};
use serde_json::json;

use crate::boards::new_board;
use crate::common::{self, TestStore};
use UnitKind::{Chapter, Unit};

/// A course of its author, in a workspace of the test's organization.
struct Course {
    store: Store,
    id: String,
    user_id: String,
    workspace_id: String,
}

/// A store with an author and a course of theirs.
async fn authors_course() -> (TestStore, Course) {
    let test = common::setup().await;
    let user_id = common::user(&test, "author").await;
    let workspace_id = common::workspace_of(&test, &[&user_id]).await;
    let mut course = Container {
        kind: ContainerKind::Course,
        title: "Course".to_owned(),
        ..new_board(&new_id(), &workspace_id, ContainerVisibility::Private)
    };
    test.insert_container_with_admin(&mut course, &user_id)
        .await
        .expect("course stored");
    let course = Course {
        store: test.store.clone(),
        id: course.id,
        user_id,
        workspace_id,
    };
    (test, course)
}

/// What is asked for to make a chapter or a unit, below `parent_id` and after `after`.
fn new_unit(kind: UnitKind, parent_id: &str, title: &str, after: Option<&str>) -> NewUnit {
    NewUnit {
        kind,
        parent_id: parent_id.to_owned(),
        after: after.map(str::to_owned),
        title: title.to_owned(),
        ..NewUnit::default()
    }
}

/// A new block of a container, to be stored.
fn a_block(container_id: &str, block_type: BlockType, title: &str) -> Block {
    Block {
        id: new_id(),
        container_id: container_id.to_owned(),
        block_type,
        title: title.to_owned(),
        ..Block::default()
    }
}

impl Course {
    /// Asks for a chapter or a unit, within the limits of a course.
    async fn create(&self, new: &NewUnit) -> Result<Written, StoreError> {
        self.store
            .create_unit(&self.id, new, CourseLimits::DEFAULT, &self.user_id)
            .await
    }

    /// Makes a chapter or a unit, last below `parent_id`.
    async fn add(&self, kind: UnitKind, parent_id: &str, title: &str) -> Block {
        self.add_after(kind, parent_id, title, None).await
    }

    async fn add_after(
        &self,
        kind: UnitKind,
        parent: &str,
        title: &str,
        after: Option<&str>,
    ) -> Block {
        self.create(&new_unit(kind, parent, title, after))
            .await
            .expect("unit or chapter stored")
            .first
    }

    /// Why the store refuses to insert the block as the author.
    async fn refused(&self, block: &mut Block) -> BlockError {
        block_error(self.store.insert_block(block, &self.user_id).await)
    }

    async fn moved(
        &self,
        id: &str,
        parent: &str,
        after: Option<&str>,
    ) -> Result<Written, StoreError> {
        let to = UnitMove {
            parent_id: parent.to_owned(),
            after: after.map(str::to_owned),
        };
        self.store.move_unit(&self.id, id, &to, &self.user_id).await
    }

    async fn delete(&self, id: &str, what: &str) {
        self.store
            .delete_block(id, &self.user_id)
            .await
            .expect(what);
    }

    async fn undelete(&self, id: &str) -> Result<Written, StoreError> {
        self.store
            .undelete_unit(&self.id, id, CourseLimits::DEFAULT, &self.user_id)
            .await
    }

    async fn tree(&self) -> Vec<UnitNode> {
        self.store.get_unit_tree(&self.id).await.expect("unit tree")
    }
}

/// The identifiers of the blocks that came back from the trash, the asked-for block first.
fn came_back(restored: &Written) -> Vec<&str> {
    std::iter::once(&restored.first)
        .chain(&restored.below)
        .map(|block| block.id.as_str())
        .collect()
}

/// The titles of what is below `parent_id` in the tree, in its order.
fn titles_below<'a>(tree: &'a [UnitNode], parent_id: &str) -> Vec<&'a str> {
    tree.iter()
        .filter(|node| node.parent_id == parent_id)
        .map(|node| node.title.as_str())
        .collect()
}

/// What the tree says a chapter or a unit is below.
fn parent_of<'a>(tree: &'a [UnitNode], id: &str) -> Option<&'a str> {
    tree.iter()
        .find(|node| node.id == id)
        .map(|node| node.parent_id.as_str())
}

fn block_error<T: std::fmt::Debug>(result: Result<T, StoreError>) -> BlockError {
    match result {
        Err(StoreError::InvalidBlock { source, .. }) => source,
        other => panic!("expected StoreError::InvalidBlock, got {other:?}"),
    }
}

#[tokio::test]
async fn outline_ordering_chapters_and_type_rules_are_enforced() {
    let (test, course) = authors_course().await;
    let ch1 = course.add(Chapter, "", "Ch 1").await;
    let ch2 = course.add(Chapter, "", "Ch 2").await;
    let ch0 = course.add_after(Chapter, "", "Ch 0", Some("")).await;
    let u_top = course.add_after(Unit, "", "Intro", Some(&ch0.id)).await;
    let u1 = course.add(Unit, &ch1.id, "U1").await;
    let u3 = course.add(Unit, &ch1.id, "U3").await;
    let u2 = course.add_after(Unit, &ch1.id, "U2", Some(&u1.id)).await;

    let tree = course.tree().await;
    let top: Vec<(&str, UnitKind)> = tree
        .iter()
        .filter(|node| node.parent_id.is_empty())
        .map(|node| (node.title.as_str(), node.kind))
        .collect();
    assert_eq!(
        top,
        [
            ("Ch 0", Chapter),
            ("Intro", Unit),
            ("Ch 1", Chapter),
            ("Ch 2", Chapter),
        ]
    );
    assert_eq!(titles_below(&tree, &ch1.id), ["U1", "U2", "U3"]);
    assert_eq!(
        (u2.parent_id.as_str(), u3.parent_id.as_str()),
        (ch1.id.as_str(), ch1.id.as_str())
    );
    let _ = (ch2, u_top);
    test.teardown().await;
}

#[tokio::test]
async fn course_and_block_type_rules_are_enforced() {
    let (test, course) = authors_course().await;
    let ch1 = course.add(Chapter, "", "Ch 1").await;
    let u_top = course.add(Unit, "", "Top").await;
    let u1 = course.add(Unit, &ch1.id, "U1").await;

    // Chapter below chapter or unit is refused, and unit below unit (max depth 2:
    // chapter -> unit).
    for (kind, below, parent, refused) in [
        (Chapter, "a chapter", &ch1.id, BlockError::ChapterBelowBlock),
        (Chapter, "a unit", &u_top.id, BlockError::ChapterBelowBlock),
        (Unit, "a unit", &u1.id, BlockError::UnitParentNotChapter),
    ] {
        assert_eq!(
            block_error(course.create(&new_unit(kind, parent, "", None)).await),
            refused,
            "{kind:?} below {below}"
        );
    }

    // Chapter with body is refused; non-unit/chapter blocks on a course are refused;
    // unit/chapter off a course are refused.
    let mut ch_body = Block {
        body: Some(Body::from_stored(json!({"type": "doc", "content": []}))),
        ..a_block(&course.id, BlockType::Chapter, "No body")
    };
    assert_eq!(
        course.refused(&mut ch_body).await,
        BlockError::BodyNotAllowed
    );

    for bad_type in [BlockType::Card, BlockType::Page, BlockType::Entry] {
        let mut wrong = a_block(&course.id, bad_type, "wrong");
        if bad_type == BlockType::Entry {
            "2026-11-22".clone_into(&mut wrong.title);
            wrong.fields.insert("date".to_owned(), json!("2026-11-22"));
        }
        assert_eq!(
            course.refused(&mut wrong).await,
            BlockError::NotUnitOnCourse,
            "{bad_type:?}"
        );
    }

    let mut board = new_board(
        &new_id(),
        &course.workspace_id,
        ContainerVisibility::Private,
    );
    test.insert_container_with_admin(&mut board, &course.user_id)
        .await
        .expect("board");
    for block_type in [BlockType::Unit, BlockType::Chapter] {
        let mut off = a_block(&board.id, block_type, "off");
        assert_eq!(
            course.refused(&mut off).await,
            BlockError::UnitOffCourse,
            "{block_type:?}"
        );
    }

    test.teardown().await;
}

#[tokio::test]
async fn course_comments_restore_order_and_sharing_rules_hold() {
    let (test, course) = authors_course().await;
    let user_id = &course.user_id;
    let ch1 = course.add(Chapter, "", "Ch 1").await;
    let u1 = course.add(Unit, &ch1.id, "U1").await;

    // Comments are allowed on units, and refused at the top of a course or on a chapter.
    let comment_on = |parent: &str| Block {
        parent_id: parent.to_owned(),
        ..a_block(&course.id, BlockType::Comment, "")
    };
    for (on, bad_parent) in [
        ("the top of the course", ""),
        ("a chapter", ch1.id.as_str()),
    ] {
        assert_eq!(
            course.refused(&mut comment_on(bad_parent)).await,
            BlockError::CommentNotOnCardOrPage,
            "a comment on {on}"
        );
    }
    let mut unit_comment = comment_on(&u1.id);
    test.insert_block(&mut unit_comment, user_id)
        .await
        .expect("comment on a unit is stored");

    // Deleting and undeleting a chapter with a commented unit restores chapter -> unit -> comment
    // and excludes the comment from the chapter's `below` count.
    course
        .delete(&ch1.id, "delete chapter with commented unit")
        .await;
    let trashed = test
        .get_deleted_units(&course.id, None)
        .await
        .expect("deleted units");
    assert_eq!(trashed.len(), 1);
    assert_eq!(trashed[0].below, 1, "comment is not counted in below");
    let restored = course
        .undelete(&ch1.id)
        .await
        .expect("undelete chapter with commented unit");
    let restored_ids = came_back(&restored);
    assert_eq!(
        restored_ids,
        [ch1.id.as_str(), u1.id.as_str(), unit_comment.id.as_str()],
        "restored in parent-before-child order"
    );

    // Sharing is allowed on courses (workspace and own space) and still refused on diaries.
    let shared = test
        .set_public_link(
            &course.id,
            fvoci_model::PublicLinkChange::On,
            "course-share-token",
            user_id,
        )
        .await
        .expect("course sharing succeeds");
    assert!(shared.enabled && !shared.token.is_empty());
    let (own, own_ws) = common::in_own_space(&test, user_id).await;
    let diary = own
        .create_diary(
            crate::diaries::new_diary(&own_ws),
            user_id,
            fvoci_model::DiaryMaking::Another,
        )
        .await
        .expect("diary stored in own space")
        .diary;
    let diary_share = own
        .set_public_link(
            &diary.id,
            fvoci_model::PublicLinkChange::On,
            "diary-share-token",
            user_id,
        )
        .await;
    assert!(
        matches!(diary_share, Err(StoreError::NotFound { .. })),
        "diary sharing stays refused: {diary_share:?}"
    );
    test.teardown().await;
}

#[tokio::test]
async fn moving_units_and_chapters_preserves_children_and_refuses_bad_targets() {
    let (test, course) = authors_course().await;
    let ch1 = course.add(Chapter, "", "Ch 1").await;
    let ch2 = course.add(Chapter, "", "Ch 2").await;
    let u1 = course.add(Unit, &ch1.id, "U1").await;
    let u2 = course.add(Unit, &ch1.id, "U2").await;

    // Move U1 into Ch 2, then move Ch 1 after Ch 2: U2 stays inside Ch 1.
    let _ = course
        .moved(&u1.id, &ch2.id, None)
        .await
        .expect("move unit into ch2");
    let _ = course
        .moved(&ch1.id, "", Some(&ch2.id))
        .await
        .expect("move ch1 after ch2");

    let tree = course.tree().await;
    assert_eq!(titles_below(&tree, ""), ["Ch 2", "Ch 1"]);
    assert_eq!(parent_of(&tree, &u1.id), Some(ch2.id.as_str()));
    assert_eq!(parent_of(&tree, &u2.id), Some(ch1.id.as_str()));

    // Move U2 to top level.
    let _ = course
        .moved(&u2.id, "", Some(""))
        .await
        .expect("move u2 to top");
    assert_eq!(
        titles_below(&course.tree().await, ""),
        ["U2", "Ch 2", "Ch 1"]
    );

    let missing = new_id();
    for (moving, target, expected) in [
        (&ch1.id, &ch2.id, BlockError::ChapterBelowBlock),
        (&ch1.id, &u2.id, BlockError::ChapterBelowBlock),
        (&u1.id, &u2.id, BlockError::UnitParentNotChapter),
        (&u1.id, &missing, BlockError::ParentNotOnContainer),
    ] {
        assert_eq!(
            block_error(course.moved(moving, target, None).await),
            expected,
            "move {moving} under {target}"
        );
    }
    test.teardown().await;
}

#[tokio::test]
async fn deleting_and_undeleting_chapters_and_orphaned_units_behave_consistently() {
    let (test, course) = authors_course().await;
    let ch = course.add(Chapter, "", "Ch 1").await;
    let u1 = course.add(Unit, &ch.id, "U1").await;
    let u2 = course.add(Unit, &ch.id, "U2").await;

    // Delete chapter: takes both child units in one deletion.
    course.delete(&ch.id, "chapter deleted").await;
    assert_eq!(course.tree().await, Vec::new());

    let trash = test
        .get_deleted_units(&course.id, None)
        .await
        .expect("trash");
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].id, ch.id);
    assert_eq!(trash[0].kind, UnitKind::Chapter);
    assert_eq!(trash[0].below, 2);

    // A unit deleted with its chapter cannot be undeleted on its own.
    let child_alone = course.undelete(&u1.id).await;
    assert!(matches!(child_alone, Err(error) if error.is_not_found()));

    // Undelete chapter: brings chapter and both units back.
    let restored = course.undelete(&ch.id).await.expect("chapter restored");
    assert_eq!(restored.below.len(), 2);
    let tree = course.tree().await;
    assert_eq!(tree.len(), 3);
    assert_eq!(titles_below(&tree, &ch.id).len(), 2);

    // Delete U1 separately, then delete its chapter, then undelete U1 -> comes back at top level.
    course.delete(&u1.id, "u1 deleted").await;
    course.delete(&ch.id, "ch deleted").await;
    let orphan = course.undelete(&u1.id).await.expect("u1 restored to top");
    assert_eq!(orphan.first.parent_id, "");
    let tree = course.tree().await;
    assert_eq!(tree.len(), 1);
    assert_eq!(
        (tree[0].id.as_str(), tree[0].parent_id.as_str()),
        (u1.id.as_str(), "")
    );

    let _ = u2;
    test.teardown().await;
}

/// Inserts `count` rows into `blocks` by cloning `template_id` with unique IDs and ranks.
async fn bulk_clone_blocks(test: &common::TestStore, template_id: &str, prefix: &str, count: u32) {
    let system = test.system();
    let query = "SELECT column_name::text FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = 'blocks' \
             ORDER BY ordinal_position";
    let columns = system.texts_unchecked(query).await.expect("columns");
    let (numbers, id_expr, fields_expr) = (
        format!("generate_series(1, {count}) AS n(i)"),
        format!("('{prefix}-0000-4000-8000-' || lpad(to_hex(n.i), 12, '0'))::uuid"),
        "jsonb_build_object('order', 'V' || lpad(to_hex(n.i), 6, '0'))".to_owned(),
    );
    let values: Vec<String> = columns
        .iter()
        .map(|col| match col.as_str() {
            "id" => id_expr.clone(),
            "fields" => fields_expr.clone(),
            other => format!("t.{other}"),
        })
        .collect();
    system
        .execute_unchecked(&format!(
            "INSERT INTO blocks ({}) SELECT {} FROM {numbers}, \
             (SELECT * FROM blocks WHERE id = '{template_id}' LIMIT 1) AS t",
            columns.join(", "),
            values.join(", ")
        ))
        .await
        .expect("bulk cloned");
}

#[tokio::test]
async fn real_limits_allow_200_chapters_and_2000_units_independently() {
    let (test, course) = authors_course().await;
    let too_many_chapters = BlockError::TooManyChapters {
        limit: CHAPTERS_PER_COURSE,
    };
    let too_many_units = BlockError::TooManyUnits {
        limit: UNITS_PER_COURSE,
    };

    // Seed 1 + 198 = 199 chapters and 1 + 1998 = 1999 units.
    let seed_ch = course.add(Chapter, "", "Ch seed").await;
    let seed_u = course.add(Unit, &seed_ch.id, "U seed").await;
    bulk_clone_blocks(&test, &seed_ch.id, "c1000000", CHAPTERS_PER_COURSE - 2).await;
    bulk_clone_blocks(&test, &seed_u.id, "a1000000", UNITS_PER_COURSE - 2).await;

    // 200th chapter succeeds; 201st chapter fails with TooManyChapters(200).
    let ch_200 = course.add(Chapter, "", "Ch 200").await;
    let ch_201 = course.create(&new_unit(Chapter, "", "Ch 201", None)).await;
    assert_eq!(block_error(ch_201), too_many_chapters);

    // 200 chapters did NOT count toward the 2,000-unit limit: 2,000th unit succeeds!
    let u_2000 = course.add(Unit, &ch_200.id, "U 2000").await;
    let u_2001 = course.create(&new_unit(Unit, "", "U 2001", None)).await;
    assert_eq!(block_error(u_2001), too_many_units);

    // What the trash holds frees its place, and comes back only into a place that is free.
    course.delete(&u_2000.id, "u_2000 deleted").await;
    course.add(Unit, "", "U replacement").await;
    let over = course.undelete(&u_2000.id).await;
    assert_eq!(
        block_error(over),
        too_many_units,
        "undeleting unit into full course must fail"
    );

    course.delete(&ch_200.id, "ch_200 deleted").await;
    course.add(Chapter, "", "Ch replacement").await;
    let over_ch = course.undelete(&ch_200.id).await;
    assert_eq!(
        block_error(over_ch),
        too_many_chapters,
        "undeleting chapter into full course must fail"
    );
    test.teardown().await;
}

#[tokio::test]
async fn concurrent_unit_creations_keep_distinct_orders_and_respect_limit() {
    let (test, course) = authors_course().await;
    let make = |title: &str, limits: CourseLimits| {
        let store = course.store.clone();
        let course_id = course.id.clone();
        let user_id = course.user_id.clone();
        let new = new_unit(Unit, "", title, None);
        async move { store.create_unit(&course_id, &new, limits, &user_id).await }
    };

    // Six concurrent creations into the same course all succeed with distinct orders.
    let results = tokio::join!(
        make("t1", CourseLimits::DEFAULT),
        make("t2", CourseLimits::DEFAULT),
        make("t3", CourseLimits::DEFAULT),
        make("t4", CourseLimits::DEFAULT),
        make("t5", CourseLimits::DEFAULT),
        make("t6", CourseLimits::DEFAULT),
    );
    let created: Vec<Block> = [
        results.0, results.1, results.2, results.3, results.4, results.5,
    ]
    .into_iter()
    .map(|r| r.expect("concurrent create succeeds").first)
    .collect();
    assert_eq!(created.len(), 6);
    let tree = course.tree().await;
    let orders: std::collections::HashSet<&str> = tree.iter().map(|n| n.order.as_str()).collect();
    assert_eq!(orders.len(), 6, "all concurrent units have distinct orders");

    // Two concurrent creations competing for the 7th and final slot: one wins, one hits limit.
    let tight = CourseLimits {
        units: 7,
        chapters: 10,
    };
    let (a, b) = tokio::join!(make("race-a", tight), make("race-b", tight));
    let mut ok = 0;
    let mut too_many = 0;
    for res in [a, b] {
        match res {
            Ok(_) => ok += 1,
            Err(StoreError::InvalidBlock {
                source: BlockError::TooManyUnits { limit: 7 },
                ..
            }) => too_many += 1,
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(
        (ok, too_many),
        (1, 1),
        "exactly one caller wins the last slot"
    );

    test.teardown().await;
}

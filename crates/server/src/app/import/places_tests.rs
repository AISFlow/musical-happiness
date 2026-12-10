use fvoci_model::{Block, Container};

use super::*;
use crate::error::Reason;

/// Blocks of one board: each its identifier, its parent and its type.
type Blocks<'a> = &'a [(&'a str, &'a str, BlockType)];

fn of(container_id: &str, kind: ContainerKind, blocks: Blocks<'_>) -> ContainersAndBlocks {
    let container = Container {
        id: container_id.to_owned(),
        kind,
        ..Container::default()
    };
    let blocks = blocks
        .iter()
        .map(|(id, parent, block_type)| Block {
            id: (*id).to_owned(),
            container_id: container_id.to_owned(),
            parent_id: (*parent).to_owned(),
            block_type: *block_type,
            ..Block::default()
        })
        .collect();
    ContainersAndBlocks {
        containers: vec![container],
        blocks,
    }
}

const LIMITS: PageLimits = PageLimits { depth: 2, pages: 3 };

fn refusal(kind: ContainerKind, blocks: Blocks<'_>) -> String {
    check(&of("w", kind, blocks), LIMITS)
        .err()
        .map_or_default(|error| error.to_string())
}

#[test]
fn a_tree_of_pages_and_their_comments_within_the_limits_is_taken() {
    let blocks = [
        ("a", "", BlockType::Page),
        ("b", "a", BlockType::Page),
        ("c", "", BlockType::Page),
        ("x", "b", BlockType::Comment),
    ];
    assert!(check(&of("w", ContainerKind::Wiki, &blocks), LIMITS).is_ok());
}

#[test]
fn what_the_store_refuses_of_a_wiki_is_refused_with_its_message() {
    let page = || BlockType::Page;
    let comment = || BlockType::Comment;
    let cases: [(Blocks<'_>, BlockError); 8] = [
        (&[("a", "", BlockType::Card)], BlockError::NotPageOnWiki),
        (&[("a", "w", page())], BlockError::ParentNotOnContainer),
        (
            &[("a", "", page()), ("b", "x", page())],
            BlockError::ParentNotOnContainer,
        ),
        (&[("a", "", comment())], BlockError::CommentNotOnCardOrPage),
        (
            &[
                ("a", "", page()),
                ("x", "a", comment()),
                ("y", "x", comment()),
            ],
            BlockError::CommentNotOnCardOrPage,
        ),
        (
            &[("a", "b", page()), ("b", "a", page())],
            BlockError::ParentBelowBlock,
        ),
        (&[("a", "a", page())], BlockError::ParentBelowBlock),
        (
            &[("a", "", page()), ("x", "a", comment()), ("b", "x", page())],
            BlockError::PageNotBelowPage,
        ),
    ];
    for (blocks, said) in cases {
        let refused = refusal(ContainerKind::Wiki, blocks);
        assert!(refused.contains(&said.to_string()), "{blocks:?}: {refused}");
    }
    let twice = refusal(ContainerKind::Wiki, &[("a", "", page()), ("a", "", page())]);
    assert!(twice.contains("two blocks"), "{twice}");
}

#[test]
fn a_board_of_more_cards_than_its_room_is_refused_before_anything_is_stored() {
    let most = usize::try_from(CARDS_PER_BOARD).expect("a count");
    let ids: Vec<String> = (0..=most).map(|index| format!("c{index}")).collect();
    let mut archive = of("b", ContainerKind::Board, &[]);
    archive.blocks = ids
        .iter()
        .map(|id| Block {
            id: id.clone(),
            container_id: "b".to_owned(),
            block_type: BlockType::Card,
            ..Block::default()
        })
        .collect();
    let refused = check(&archive, LIMITS)
        .err()
        .map_or_default(|e| e.to_string());
    let too_many = BlockError::TooManyCards {
        limit: CARDS_PER_BOARD,
    };
    assert!(refused.contains(&too_many.to_string()), "{refused}");
    // A template is not counted.
    if let Some(last) = archive.blocks.last_mut() {
        last.fields.insert("isTemplate".to_owned(), true.into());
    }
    assert!(check(&archive, LIMITS).is_ok());
}

#[test]
fn what_the_store_refuses_of_a_board_is_refused_and_what_nothing_leads_to_is_left() {
    let cases: [(Blocks<'_>, BlockError); 5] = [
        (&[("p", "", BlockType::Page)], BlockError::PageOffWiki),
        (
            &[("c", "w", BlockType::Card)],
            BlockError::ParentNotOnContainer,
        ),
        (
            &[("x", "", BlockType::Comment)],
            BlockError::CommentNotOnCardOrPage,
        ),
        (
            &[
                ("c", "", BlockType::Card),
                ("x", "c", BlockType::Comment),
                ("v", "x", BlockType::View),
            ],
            BlockError::ParentIsComment,
        ),
        (
            &[("c", "other", BlockType::Card)],
            BlockError::ParentNotOnContainer,
        ),
    ];
    for (blocks, said) in cases {
        let mut archive = of("w", ContainerKind::Board, blocks);
        archive.containers.push(Container {
            id: "other".to_owned(),
            ..Container::default()
        });
        let refused = check(&archive, LIMITS).err().map(|error| error.to_string());
        let refused = refused.unwrap_or_default();
        assert!(refused.contains(&said.to_string()), "{blocks:?}: {refused}");
    }
    let card = BlockType::Card;
    let dropped_later = [("c", "gone", card), ("x", "c", BlockType::Comment)];
    assert!(check(&of("w", ContainerKind::Board, &dropped_later), LIMITS).is_ok());
    // A parent on another board of the same file.
    let mut two = of("w", ContainerKind::Board, &[("c", "", card)]);
    let other = of("o", ContainerKind::Board, &[("d", "c", card)]);
    two.containers.extend(other.containers);
    two.blocks.extend(other.blocks);
    let refused = check(&two, LIMITS).expect_err("a parent of another board");
    assert!(
        refused
            .to_string()
            .contains(&BlockError::ParentNotOnContainer.to_string())
    );
}

#[test]
fn a_tree_past_the_limits_is_refused_with_them() {
    let page = || BlockType::Page;
    let deep = [("a", "", page()), ("b", "a", page()), ("c", "b", page())];
    let error = check(&of("w", ContainerKind::Wiki, &deep), LIMITS).expect_err("too deep");
    assert_eq!(error.reason(), Some(Reason::PageTooDeep));
    let wide = [
        ("a", "", page()),
        ("b", "", page()),
        ("c", "", page()),
        ("d", "", page()),
    ];
    let error = check(&of("w", ContainerKind::Wiki, &wide), LIMITS).expect_err("too many");
    assert_eq!(error.reason(), Some(Reason::TooManyPages));
}

#[test]
fn a_chain_of_many_pages_is_refused_by_their_count_at_once() {
    let ids: Vec<String> = (0..200_000).map(|at| format!("p{at}")).collect();
    let blocks: Vec<(&str, &str, BlockType)> = ids
        .iter()
        .enumerate()
        .map(|(at, id)| {
            let parent = if at == 0 { "" } else { ids[at - 1].as_str() };
            (id.as_str(), parent, BlockType::Page)
        })
        .collect();
    let archive = of("w", ContainerKind::Wiki, &blocks);
    let limits = PageLimits {
        depth: 10,
        pages: 5_000,
    };
    let error = check(&archive, limits).expect_err("too many");
    assert_eq!(error.reason(), Some(Reason::TooManyPages));
}

#[test]
fn a_course_outline_within_limits_is_taken_and_violations_are_refused() {
    let chapter = || BlockType::Chapter;
    let unit = || BlockType::Unit;
    let comment = || BlockType::Comment;
    let valid = [
        ("ch1", "", chapter()),
        ("u1", "ch1", unit()),
        ("u2", "", unit()),
        ("cm1", "u1", comment()),
        ("cm2", "u2", comment()),
    ];
    assert!(check(&of("c", ContainerKind::Course, &valid), LIMITS).is_ok());

    let cases: [(Blocks<'_>, BlockError); 9] = [
        (&[("a", "", BlockType::Card)], BlockError::NotUnitOnCourse),
        (&[("a", "", BlockType::Page)], BlockError::NotUnitOnCourse),
        (
            &[("ch1", "", chapter()), ("ch2", "ch1", chapter())],
            BlockError::ChapterBelowBlock,
        ),
        (
            &[("u1", "", unit()), ("ch1", "u1", chapter())],
            BlockError::ChapterBelowBlock,
        ),
        (
            &[("u1", "", unit()), ("u2", "u1", unit())],
            BlockError::UnitParentNotChapter,
        ),
        (
            &[("u1", "missing", unit())],
            BlockError::ParentNotOnContainer,
        ),
        (
            &[("cm1", "", comment())],
            BlockError::CommentNotOnCardOrPage,
        ),
        (
            &[("ch1", "", chapter()), ("cm1", "ch1", comment())],
            BlockError::CommentNotOnCardOrPage,
        ),
        (
            &[
                ("u1", "", unit()),
                ("cm1", "u1", comment()),
                ("cm2", "cm1", comment()),
            ],
            BlockError::CommentNotOnCardOrPage,
        ),
    ];
    for (blocks, said) in cases {
        let refused = refusal(ContainerKind::Course, blocks);
        assert!(refused.contains(&said.to_string()), "{blocks:?}: {refused}");
    }
    for other in [ContainerKind::Board, ContainerKind::Wiki] {
        for block_type in [unit(), chapter()] {
            let refused = refusal(other, &[("u1", "", block_type)]);
            assert!(
                refused.contains(&BlockError::UnitOffCourse.to_string()),
                "{other:?}: {refused}"
            );
        }
    }
    let twice = refusal(
        ContainerKind::Course,
        &[("u1", "", unit()), ("u1", "", unit())],
    );
    assert!(twice.contains("two blocks"), "{twice}");

    // 200 chapters + 2,000 units is allowed; one more of either is refused.
    let chapter_ids: Vec<String> = (0..CHAPTERS_PER_COURSE).map(|i| format!("c{i}")).collect();
    let unit_ids: Vec<String> = (0..UNITS_PER_COURSE).map(|i| format!("u{i}")).collect();
    let mut at_limit: Vec<(&str, &str, BlockType)> = chapter_ids
        .iter()
        .map(|id| (id.as_str(), "", chapter()))
        .collect();
    at_limit.extend(
        unit_ids
            .iter()
            .map(|id| (id.as_str(), chapter_ids[0].as_str(), unit())),
    );
    assert!(check(&of("c", ContainerKind::Course, &at_limit), LIMITS).is_ok());

    let mut extra_chapter = at_limit.clone();
    extra_chapter.push(("c_extra", "", chapter()));
    let error = check(&of("c", ContainerKind::Course, &extra_chapter), LIMITS)
        .expect_err("too many chapters");
    assert_eq!(error.reason(), Some(Reason::TooManyChapters));

    let mut extra_unit = at_limit;
    extra_unit.push(("u_extra", "", unit()));
    let error =
        check(&of("c", ContainerKind::Course, &extra_unit), LIMITS).expect_err("too many units");
    assert_eq!(error.reason(), Some(Reason::TooManyUnits));
}

#[test]
fn diary_archive_days_enforce_reach_uniqueness_and_entry_limit() {
    let today = "2026-11-21".parse::<DiaryDate>().expect("today");
    let entry_type = BlockType::Entry;
    let make_entry = |id: &'static str, date: &'static str| BlockPlace {
        id,
        container_id: "d",
        parent_id: "",
        block_type: &entry_type,
        is_template: false,
        diary_date: Some(date.parse::<DiaryDate>().expect("date")),
    };
    let within = make_entry("e1", "2026-11-23");
    assert!(check_days_at("d", &[within], Some(today)).is_ok());

    let too_far = make_entry("e2", "2026-11-24");
    let err = check_days_at("d", &[within, too_far], Some(today))
        .expect_err("three days ahead is refused");
    assert!(err.to_string().contains("2026-11-24"), "{err}");

    let dup_a = make_entry("e3", "2026-11-20");
    let dup_b = make_entry("e4", "2026-11-20");
    let err =
        check_days_at("d", &[dup_a, dup_b], Some(today)).expect_err("duplicate date is refused");
    assert!(err.to_string().contains("two entries"), "{err}");

    let too_many_count = usize::try_from(fvoci_model::ENTRIES_PER_DIARY).expect("usize") + 1;
    let many: Vec<BlockPlace<'_>> = vec![within; too_many_count];
    let err = check_days_at("d", &many, Some(today)).expect_err("over entry limit");
    assert_eq!(err.reason(), Some(Reason::TooManyEntries));
}

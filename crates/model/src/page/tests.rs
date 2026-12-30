use super::*;

fn between(before: Option<&str>, after: Option<&str>) -> String {
    order_between(before, after).expect("an order between the two")
}

/// A sequence of numbers that is the same in every run.
struct Sequence(u64);

impl Sequence {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(limit).expect("a small limit"))
            .expect("less than the limit")
    }
}

#[test]
fn the_first_order_leaves_room_on_both_sides() {
    let first = between(None, None);
    assert_eq!(first, "V");
    assert!(between(None, Some(&first)) < first);
    assert!(between(Some(&first), None) > first);
}

#[test]
fn orders_between_two_are_between_them_wherever_they_are_asked_for() {
    let mut places = Sequence(0x2545_F491_4F6C_DD1D);
    let mut orders: Vec<String> = Vec::new();
    for _ in 0..3000 {
        let at = places.below(orders.len() + 1);
        let before = at.checked_sub(1).map(|index| orders[index].as_str());
        let after = orders.get(at).map(String::as_str);
        let made = between(before, after);
        assert!(
            before.is_none_or(|before| before < made.as_str())
                && after.is_none_or(|after| made.as_str() < after),
            "{made:?} is between {before:?} and {after:?}"
        );
        assert!(
            !made.ends_with('0') && made.bytes().all(|byte| DIGITS.contains(&byte)),
            "{made:?} is an order"
        );
        orders.insert(at, made);
    }
    assert!(orders.is_sorted_by(|one, other| one < other));
}

#[test]
fn orders_next_to_each_other_still_have_one_between() {
    for (before, after) in [
        ("1", "2"),
        ("V", "V1"),
        ("Vz", "W"),
        ("01", "1"),
        ("z", "z1"),
    ] {
        let made = between(Some(before), Some(after));
        assert!(
            before < made.as_str() && made.as_str() < after,
            "{made:?} is between {before:?} and {after:?}"
        );
    }
    assert_eq!(between(None, Some("1")), "0z");
    assert_eq!(between(None, Some("01")), "00z");
    assert_eq!(between(Some("V"), Some("W")), "VV");
    assert_eq!(between(Some("z"), None), "z1");
}

#[test]
fn pages_added_at_one_end_keep_short_orders() {
    let (mut last, mut first) = (between(None, None), between(None, None));
    for _ in 0..1000 {
        last = between(Some(&last), None);
        first = between(None, Some(&first));
    }
    assert!(last.len() <= 20, "{last:?} after a thousand at the end");
    assert!(first.len() <= 20, "{first:?} after a thousand at the start");
}

#[test]
fn what_is_no_order_or_not_in_order_is_refused() {
    for malformed in ["", "V0", "a-b", "ö"] {
        assert_eq!(
            order_between(Some(malformed), None),
            Err(OrderError::Malformed),
            "{malformed:?}"
        );
        assert_eq!(
            order_between(None, Some(malformed)),
            Err(OrderError::Malformed),
            "{malformed:?}"
        );
    }
    assert_eq!(
        order_between(Some("V"), Some("V")),
        Err(OrderError::NotInOrder)
    );
    assert_eq!(
        order_between(Some("W"), Some("V")),
        Err(OrderError::NotInOrder)
    );
}

#[test]
fn a_page_is_a_block_no_write_of_blocks_makes() {
    use crate::{BlockError, BlockType};

    let page: BlockType = "page".parse().expect("known type");
    assert_eq!(page, BlockType::Page);
    assert_eq!(page.as_str(), "page");
    assert!(page.has_body() && !page.is_current());
    assert_eq!(
        BlockError::type_not_current(&page),
        BlockError::PageByBlocks
    );
    // Its body is edited together as a card's, an entry's and a unit's are.
    let with_room: Vec<&str> = ["card", "page", "comment", "view", "attachment", "chapter"]
        .into_iter()
        .filter(|name| name.parse::<BlockType>().expect("known type").has_room())
        .collect();
    assert_eq!(with_room, ["card", "page"]);
}

#[test]
fn the_fields_of_a_page_are_an_icon_and_an_order_the_server_made() {
    use serde_json::json;

    use crate::{BlockError, BlockType};

    let with = |field: &str, value: Value| {
        let mut block = Block {
            container_id: "w".to_owned(),
            block_type: BlockType::Page,
            ..Block::default()
        };
        block.fields.insert(field.to_owned(), value);
        block.validate()
    };
    for (field, value) in [
        (PAGE_ICON_FIELD, json!("📄")),
        (PAGE_ICON_FIELD, json!(null)),
        (PAGE_ORDER_FIELD, json!("V1")),
        ("anything", json!(5)),
    ] {
        assert_eq!(with(field, value.clone()), Ok(()), "{field}: {value}");
    }
    for (field, value) in [
        (PAGE_ICON_FIELD, json!(5)),
        (PAGE_ORDER_FIELD, json!(5)),
        (PAGE_ORDER_FIELD, json!("")),
        (PAGE_ORDER_FIELD, json!("V0")),
        (PAGE_ORDER_FIELD, json!("a b")),
    ] {
        assert!(
            matches!(
                with(field, value.clone()),
                Err(BlockError::InvalidPageField { field: refused, .. }) if refused == field
            ),
            "{field}: {value}"
        );
    }
}

#[test]
fn a_page_is_read_from_its_block_and_changed_through_it() {
    use serde_json::json;

    use crate::BlockType;

    let mut block = Block {
        id: "p".to_owned(),
        container_id: "w".to_owned(),
        parent_id: "above".to_owned(),
        block_type: BlockType::Page,
        title: "Welcome".to_owned(),
        created_by: "maker".to_owned(),
        modified_by: "editor".to_owned(),
        created_at: 1,
        updated_at: 2,
        ..Block::default()
    };
    block.fields.insert(PAGE_ICON_FIELD.to_owned(), json!("👋"));
    block.fields.insert(PAGE_ORDER_FIELD.to_owned(), json!("V"));
    let node = PageNode::from(block.clone());
    let page = Page::from(block);
    let fields = [
        page.wiki_id.as_str(),
        page.parent_id.as_str(),
        page.icon.as_str(),
        page.order.as_str(),
    ];
    assert_eq!(fields, ["w", "above", "👋", "V"]);
    assert_eq!(node.id, page.id);
    assert_eq!(node.parent_id, page.parent_id);
    assert_eq!(node.title, page.title);
    assert_eq!(node.icon, page.icon);
    assert_eq!(node.order, page.order);
    assert_eq!(node.updated_at, 2);

    let patch = PagePatch {
        title: Some("Start".to_owned()),
        icon: Some(String::new()),
        ..PagePatch::default()
    };
    assert_eq!(patch.check_request(), Ok(()));
    let of_block = patch.into_block_patch();
    assert_eq!(of_block.title.as_deref(), Some("Start"));
    assert_eq!(of_block.updated_fields[PAGE_ICON_FIELD], json!(""));
    assert!(of_block.parent_id.is_none());

    let long = "t".repeat(BLOCK_TITLE_MAX_CHARS + 1);
    assert!(
        TITLE_TOO_LONG.contains(&BLOCK_TITLE_MAX_CHARS.to_string()),
        "the refusal says the limit there is"
    );
    let refused = PagePatch {
        title: Some(long.clone()),
        icon: Some("ab".to_owned()),
        body: BodyChange::Clear,
        ..PagePatch::default()
    }
    .check_request()
    .expect_err("refused");
    assert_eq!(refused.len(), 3, "{refused}");
    let refused = NewPage {
        title: long,
        icon: "ab".to_owned(),
        ..NewPage::default()
    }
    .check_request()
    .expect_err("refused");
    assert_eq!(refused.len(), 2, "{refused}");
    let moved: Result<PagePatch, _> = serde_json::from_value(json!({"parentId": "p"}));
    assert!(moved.is_err(), "a patch has no place to move the page to");
}

#[test]
fn the_tree_lists_pages_by_order_and_then_by_identifier() {
    let page = |id: &str, order: &str| PageNode {
        id: id.to_owned(),
        order: order.to_owned(),
        ..PageNode::default()
    };
    let mut pages = [page("b", "V"), page("c", "1"), page("a", "V")];
    sort_pages(&mut pages);
    let ids: Vec<&str> = pages.iter().map(|page| page.id.as_str()).collect();
    assert_eq!(ids, ["c", "a", "b"]);
}

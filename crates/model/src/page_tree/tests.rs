use super::*;

fn node(id: &str, parent_id: &str, order: &str) -> PageNode {
    PageNode {
        id: id.to_owned(),
        parent_id: parent_id.to_owned(),
        order: order.to_owned(),
        ..PageNode::default()
    }
}

/// a ─ b ─ c, and d at the top.
fn tree() -> PageTree {
    [
        node("a", "", "V"),
        node("b", "a", "V"),
        node("c", "b", "V"),
        node("d", "", "W"),
    ]
    .into_iter()
    .collect()
}

fn limits(depth: u32, pages: u32) -> PageLimits {
    PageLimits { depth, pages }
}

#[test]
fn spread_orders_are_short_valid_and_leave_room_between_every_two() {
    for count in [1, 2, 30, 61, 62, 63, 500, 5_000] {
        let orders = spread_orders(count);
        assert_eq!(orders.len(), count);
        assert!(
            orders.iter().all(|order| order.len() <= 3),
            "{count}: {:?}",
            orders.iter().map(String::len).max()
        );
        let mut bounds: Vec<Option<&str>> = vec![None];
        bounds.extend(orders.iter().map(|order| Some(order.as_str())));
        bounds.push(None);
        for pair in bounds.windows(2) {
            let between = order_between(pair[0], pair[1])
                .unwrap_or_else(|error| panic!("{count}: {pair:?}: {error}"));
            assert!(between.len() <= 4, "{count}: {pair:?} gives {between:?}");
        }
    }
}

#[test]
fn depth_and_height_count_the_pages_on_the_way() {
    let tree = tree();
    assert_eq!(
        ["", "a", "b", "c", "d", "none"].map(|id| tree.depth(id)),
        [0, 1, 2, 3, 1, 0]
    );
    assert_eq!(
        ["a", "b", "c", "d", "none"].map(|id| tree.height(id)),
        [3, 2, 1, 1, 0]
    );
    assert_eq!(tree.below("a"), ["a", "b", "c"]);
}

#[test]
fn a_page_moves_neither_below_itself_nor_deeper_than_the_limit() {
    let tree = tree();
    let roomy = limits(10, 100);
    for parent in ["a", "b", "c"] {
        assert_eq!(
            tree.check_move("a", parent, roomy),
            Err(BlockError::ParentBelowBlock),
            "{parent}"
        );
    }
    assert_eq!(tree.check_move("b", "d", roomy), Ok(()));
    assert_eq!(tree.check_move("b", "", roomy), Ok(()));
    assert_eq!(
        tree.check_move("b", "none", roomy),
        Err(BlockError::ParentNotOnContainer)
    );
    // b and c below d are at depths 2 and 3; below c's place, deeper.
    assert_eq!(tree.check_move("b", "d", limits(3, 100)), Ok(()));
    assert_eq!(
        tree.check_move("d", "c", limits(3, 100)),
        Err(BlockError::PageTooDeep { limit: 3 })
    );
    assert_eq!(
        tree.check_room("c", 1, 1, limits(3, 100)),
        Err(BlockError::PageTooDeep { limit: 3 })
    );
    assert_eq!(tree.check_room("b", 1, 1, limits(3, 5)), Ok(()));
    assert_eq!(
        tree.check_room("b", 1, 2, limits(3, 5)),
        Err(BlockError::TooManyPages { limit: 5 })
    );
}

#[test]
fn a_whole_tree_is_held_to_its_depth_and_its_count() {
    let tree = tree();
    assert_eq!(tree.check_whole(limits(3, 4)), Ok(()));
    assert_eq!(
        tree.check_whole(limits(2, 4)),
        Err(BlockError::PageTooDeep { limit: 2 })
    );
    assert_eq!(
        tree.check_whole(limits(3, 3)),
        Err(BlockError::TooManyPages { limit: 3 })
    );
    assert_eq!(PageTree::default().check_whole(limits(1, 0)), Ok(()));
}

#[test]
fn pages_deeper_than_a_lowered_limit_move_as_long_as_no_deeper() {
    let tree = tree();
    // c is at depth 3, below a limit of 2 lowered since.
    assert_eq!(tree.check_move("c", "b", limits(2, 100)), Ok(()));
    assert_eq!(tree.check_move("c", "a", limits(2, 100)), Ok(()));
    assert_eq!(tree.check_move("b", "", limits(2, 100)), Ok(()));
    assert_eq!(
        tree.check_move("d", "b", limits(2, 100)),
        Err(BlockError::PageTooDeep { limit: 2 })
    );
}

#[test]
fn a_page_far_past_a_lowered_limit_moves_among_its_siblings() {
    let tree = tree();
    // c is at depth 3, two levels below a limit of 1.
    assert_eq!(tree.check_move("c", "b", limits(1, 100)), Ok(()));
    assert_eq!(
        tree.check_move("c", "nowhere", limits(1, 100)),
        Err(BlockError::ParentNotOnContainer)
    );
    // A page the tree does not have goes nowhere deeper than nothing.
    assert_eq!(tree.check_move("unknown", "", limits(1, 100)), Ok(()));
}

#[test]
fn a_page_is_at_the_place_it_already_has() {
    let tree = tree();
    assert_eq!(tree.is_at("d", "", None), Ok(true));
    assert_eq!(tree.is_at("d", "", Some("a")), Ok(true));
    assert_eq!(tree.is_at("d", "", Some("")), Ok(false));
    assert_eq!(tree.is_at("a", "", Some("")), Ok(true));
    assert_eq!(tree.is_at("b", "", None), Ok(false));
    assert_eq!(
        tree.is_at("d", "", Some("d")),
        Err(BlockError::AfterNotSibling)
    );
}

#[test]
fn a_cycle_of_parents_ends_every_walk() {
    let tree: PageTree = [node("a", "b", "V"), node("b", "a", "V")]
        .into_iter()
        .collect();
    assert_eq!(tree.depth("a"), 3);
    assert_eq!(tree.below("a"), ["a", "b"]);
    assert!(tree.height("a") <= 2);
}

#[test]
fn a_place_between_two_leaves_the_siblings_as_they_are() {
    let tree = tree();
    let place = tree.place("", Some("a"), "").expect("a place");
    assert!("V" < place.order.as_str() && place.order.as_str() < "W");
    assert_eq!(place.renumbered, []);
    assert_eq!(tree.place("", Some(""), "").expect("first").order, "U");
    assert_eq!(tree.place("", None, "").expect("last").order, "X");
    // Moved within its parent, a page is not its own neighbour.
    assert_eq!(tree.place("", None, "d").expect("last").order, "W");
    assert_eq!(
        tree.place("", Some("d"), "d"),
        Err(BlockError::AfterNotSibling)
    );
    assert_eq!(
        tree.place("", Some("b"), ""),
        Err(BlockError::AfterNotSibling)
    );
}

#[test]
fn siblings_of_one_order_or_none_are_numbered_anew() {
    for orders in [["V", "V", "V"], ["", "", ""], ["V0", "V", "W"]] {
        let tree: PageTree = [
            node("p", "", orders[0]),
            node("q", "", orders[1]),
            node("r", "", orders[2]),
        ]
        .into_iter()
        .collect();
        let listed: Vec<String> = tree.siblings("", "").into_iter().map(|p| p.id).collect();
        for after in [Some(""), Some(listed[0].as_str()), Some("r"), None] {
            let place = tree.place("", after, "").expect("a place");
            let mut ordered: Vec<(String, String)> = listed
                .iter()
                .map(|id| {
                    let renumbered = place.renumbered.iter().find(|(one, _)| one == id);
                    let order = renumbered
                        .map_or_else(|| tree.pages[id].order.clone(), |(_, order)| order.clone());
                    (id.clone(), order)
                })
                .collect();
            ordered.push(("new".to_owned(), place.order));
            ordered.sort_by(|one, other| one.1.cmp(&other.1));
            let orders: Vec<&str> = ordered.iter().map(|(_, order)| order.as_str()).collect();
            assert!(
                orders.windows(2).all(|pair| pair[0] < pair[1]),
                "{orders:?} after {after:?}"
            );
            let at = ordered.iter().position(|(id, _)| id == "new");
            let expected = match after {
                None => Some(3),
                Some("") => Some(0),
                Some(after) => listed.iter().position(|id| id == after).map(|at| at + 1),
            };
            assert_eq!(at, expected, "{orders:?} after {after:?}");
        }
    }
}

#[test]
fn an_order_grown_too_long_has_its_siblings_numbered_anew() {
    let long = format!("V{}", "1".repeat(ORDER_MAX_CHARS));
    let tree: PageTree = [node("p", "", &long), node("q", "", &format!("{long}2"))]
        .into_iter()
        .collect();
    let place = tree.place("", Some("p"), "").expect("a place");
    assert!(place.order.len() <= ORDER_MAX_CHARS);
    assert_eq!(place.renumbered.len(), 2, "{place:?}");
}

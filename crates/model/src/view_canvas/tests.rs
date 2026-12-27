use serde_json::{Map, Value, json};

use super::{
    CANVAS_DRAWN_EDGES_MAX, CANVAS_EDGES_FIELD, CANVAS_ITEMS_FIELD, CANVAS_ITEMS_MAX,
    CANVAS_POSITIONS_FIELD, CANVAS_POSITIONS_MAX, clear_whiteboard_references_but,
    is_canvas_positions, rename_whiteboard, whiteboard_ids,
};
use crate::knowledge::JsonCanvas;
use crate::view_fields::{ViewFieldsError, drop_malformed_view_fields, validate_view_fields};
use crate::{JsonMap, new_id};

#[test]
fn positions_name_cards_by_identifier_and_hold_points() {
    let card = new_id();
    assert!(is_canvas_positions(&JsonMap::new()));
    let valid = json!({ card.clone(): { "x": -40.5, "y": 1_000_000 } });
    assert!(is_canvas_positions(valid.as_object().expect("object")));
    for refused in [
        json!({ "not an id": { "x": 0, "y": 0 } }),
        json!({ card.clone(): { "x": 0 } }),
        json!({ card.clone(): { "x": 0, "y": 0, "z": 0 } }),
        json!({ card.clone(): { "x": "0", "y": 0 } }),
        json!({ card.clone(): { "x": 1_000_001, "y": 0 } }),
        json!({ card.clone(): { "x": 0, "y": -1e300 } }),
        json!({ card: [0, 0] }),
    ] {
        assert!(
            !is_canvas_positions(refused.as_object().expect("object")),
            "{refused}"
        );
    }
}

#[test]
fn positions_hold_at_most_the_limit() {
    let point = json!({ "x": 0, "y": 0 });
    let mut positions: Map<String, serde_json::Value> = (0..CANVAS_POSITIONS_MAX)
        .map(|_| (new_id(), point.clone()))
        .collect();
    assert!(is_canvas_positions(&positions));
    positions.insert(new_id(), point);
    assert!(!is_canvas_positions(&positions));
}

/// Where a reader looks at a canvas from is their device's, no member of the view: a
/// write of `canvasViewport` is refused, and a view stored with it is read without it,
/// the places of its cards kept.
#[test]
fn a_canvas_view_holds_no_viewport() {
    let mut fields = JsonMap::new();
    fields.insert("viewType".to_owned(), json!("canvas"));
    fields.insert(CANVAS_POSITIONS_FIELD.to_owned(), json!({}));
    fields.insert(
        "canvasViewport".to_owned(),
        json!({ "x": 1, "y": 2, "zoom": 1 }),
    );
    assert_eq!(
        validate_view_fields(&fields),
        Err(ViewFieldsError::UnknownField {
            field: "canvasViewport".to_owned()
        })
    );
    assert_eq!(
        drop_malformed_view_fields(&mut fields),
        ["canvasViewport"],
        "the stored view read"
    );
    assert_eq!(validate_view_fields(&fields), Ok(()));
    assert!(fields.contains_key(CANVAS_POSITIONS_FIELD), "{fields:?}");
}

/// `canvasItems` of one item, `item` with a place and a size.
fn placed(mut item: Value) -> Value {
    for (member, number) in [("x", 10), ("y", -20), ("width", 200), ("height", 120)] {
        item[member] = json!(number);
    }
    item
}

fn sticky() -> Value {
    placed(json!({"kind": "sticky", "text": "Idea\nmore", "color": "amber"}))
}

fn view_of(field: &str, members: Value) -> JsonMap {
    JsonMap([(field.to_owned(), members)].into_iter().collect())
}

#[test]
fn items_and_edges_hold_only_what_a_whiteboard_can_draw() {
    let page = new_id();
    let with = |member: &str, value: Value| {
        let mut item = sticky();
        item[member] = value;
        item
    };
    let reference = |kind: &str, target: &str| {
        placed(json!({"kind": "reference", "targetKind": kind, "targetId": target}))
    };
    let mut named_reference = reference("wiki", &page);
    named_reference["title"] = json!("Payroll");
    let titled =
        |long: usize| placed(json!({"kind": "frame", "title": "a".repeat(long), "order": 0}));
    let labeled =
        |long: usize| placed(json!({"kind": "shape", "shape": "rect", "label": "a".repeat(long)}));
    let edge = |member: &str, value: Value| {
        let mut edge = json!({"from": page, "to": "note_1"});
        edge[member] = value;
        edge
    };
    let cases = [
        (CANVAS_ITEMS_FIELD, sticky(), true),
        (CANVAS_ITEMS_FIELD, with("x", json!(1_000_000)), true),
        (CANVAS_ITEMS_FIELD, with("x", json!(1_000_001)), false),
        (CANVAS_ITEMS_FIELD, with("width", json!(39.9)), false),
        (CANVAS_ITEMS_FIELD, with("height", json!(20_001)), false),
        (
            CANVAS_ITEMS_FIELD,
            with("text", json!("가".repeat(4000))),
            true,
        ),
        (
            CANVAS_ITEMS_FIELD,
            with("text", json!("a".repeat(4001))),
            false,
        ),
        (CANVAS_ITEMS_FIELD, with("text", json!("a\0b")), false),
        (CANVAS_ITEMS_FIELD, with("color", json!("#ff0000")), false),
        (CANVAS_ITEMS_FIELD, with("order", json!(1)), false),
        (CANVAS_ITEMS_FIELD, with("kind", json!("frame")), false),
        (CANVAS_ITEMS_FIELD, reference("wiki", &page), true),
        (CANVAS_ITEMS_FIELD, reference("wiki", "home"), false),
        (
            CANVAS_ITEMS_FIELD,
            reference("paper", "kim2026attention"),
            true,
        ),
        (CANVAS_ITEMS_FIELD, reference("paper", "../kim"), false),
        (CANVAS_ITEMS_FIELD, reference("diary", &page), false),
        (CANVAS_ITEMS_FIELD, titled(160), true),
        (CANVAS_ITEMS_FIELD, titled(161), false),
        (CANVAS_ITEMS_FIELD, labeled(500), true),
        (CANVAS_ITEMS_FIELD, labeled(501), false),
        // What a reference names is called what each reader may read: no title is stored.
        (CANVAS_ITEMS_FIELD, named_reference, false),
        (CANVAS_EDGES_FIELD, edge("label", json!("so")), true),
        (CANVAS_EDGES_FIELD, edge("fromEnd", json!("arrow")), true),
        (CANVAS_EDGES_FIELD, edge("toEnd", json!("dot")), false),
        (CANVAS_EDGES_FIELD, edge("to", json!(page)), false),
        (CANVAS_EDGES_FIELD, edge("to", json!("a/b")), false),
        (
            CANVAS_EDGES_FIELD,
            edge("label", json!("a".repeat(161))),
            false,
        ),
        (CANVAS_EDGES_FIELD, json!({"from": page}), false),
    ];
    for (field, member, holds) in cases {
        let name = if field == CANVAS_EDGES_FIELD {
            "e_1"
        } else {
            "one"
        };
        let mut fields = view_of(field, json!({name: member}));
        assert_eq!(validate_view_fields(&fields).is_ok(), holds, "{member}");
        drop_malformed_view_fields(&mut fields);
        assert_eq!(fields.is_empty(), !holds, "{member}");
    }
    // The words of apps/web/src/lib/logic/canvas-items.ts.
    let colors = ["amber", "blue", "green", "pink", "purple", "neutral"];
    let shapes = ["rect", "ellipse", "diamond", "callout"];
    for (color, shape) in colors.iter().zip(shapes.iter().cycle()) {
        let drawn = json!({"kind": "shape", "shape": shape, "label": "", "color": color});
        let fields = view_of(CANVAS_ITEMS_FIELD, json!({"one": placed(drawn)}));
        assert_eq!(validate_view_fields(&fields), Ok(()), "{color} {shape}");
    }
}

/// A name is of an item, of an edge or of a card, never of two of them.
#[test]
fn a_view_holds_so_many_items_and_edges_by_names_of_their_own() {
    let page = new_id();
    let drawn = json!({"from": page, "to": "note_1"});
    for (name, item, line) in [
        ("a".repeat(64), true, false),
        ("a".repeat(65), false, false),
        ("a.b".into(), false, false),
        ("e_b".into(), false, true),
        (page, false, false),
    ] {
        let one = |field, member: &Value| {
            validate_view_fields(&view_of(field, json!({name.clone(): member}))).is_ok()
        };
        assert_eq!(one(CANVAS_ITEMS_FIELD, &sticky()), item, "item {name}");
        assert_eq!(one(CANVAS_EDGES_FIELD, &drawn), line, "edge {name}");
    }
    for (field, name, member, most) in [
        (CANVAS_ITEMS_FIELD, "i_", sticky(), CANVAS_ITEMS_MAX),
        (CANVAS_EDGES_FIELD, "e_", drawn, CANVAS_DRAWN_EDGES_MAX),
    ] {
        for (count, holds) in [(most, true), (most + 1, false)] {
            let many = (0..count).map(|n| (format!("{name}{n}"), member.clone()));
            let fields = view_of(field, Value::Object(many.collect()));
            assert_eq!(validate_view_fields(&fields).is_ok(), holds, "{count}");
        }
    }
}

#[test]
fn a_whiteboard_comes_back_from_json_canvas_as_it_went() {
    let (page, card) = (new_id(), new_id());
    let items = json!({
        "s": sticky(),
        "f": placed(json!({"kind": "frame", "title": "Intro", "color": "neutral", "order": 7})),
        "d": placed(json!({"kind": "shape", "shape": "diamond", "label": "", "color": "pink"})),
        "w": placed(json!({"kind": "reference", "targetKind": "wiki", "targetId": page})),
        "p": placed(json!({"kind": "reference", "targetKind": "paper", "targetId": "kim2026"})),
    });
    let edges = json!({
        "e_1": {"from": card, "to": "s", "label": "so", "fromEnd": "none", "toEnd": "arrow",
              "color": "blue", "dashed": true},
        "e_2": {"from": "f", "to": "d"},
        "e_gone": {"from": "s", "to": new_id()},
    });
    let mut fields = view_of(CANVAS_ITEMS_FIELD, items.clone());
    fields.0.insert(CANVAS_EDGES_FIELD.to_owned(), edges);
    let mut canvas: JsonCanvas = serde_json::from_value(json!({"nodes": [
        {"id": card, "type": "text", "x": 0, "y": 0, "width": 220, "height": 76, "text": "# A"}
    ]}))
    .expect("a canvas");
    canvas.add_whiteboard(&fields);
    // What another program wrote in a reference may be a title some reader may not see.
    for node in &mut canvas.nodes {
        if node.id == "w" {
            node.text = Some("Payroll".to_owned());
        }
    }
    assert_eq!(
        canvas.nodes[0].kind, "group",
        "a frame lies under the cards"
    );

    let sent = serde_json::to_string(&canvas).expect("JSON");
    let read: JsonCanvas = serde_json::from_str(&sent).expect("a canvas");
    assert_eq!(read, canvas);
    let (cards, whiteboard) = read.checked().expect("parted");
    assert_eq!((cards.nodes.len(), cards.edges.len()), (1, 0));
    let back = whiteboard.whiteboard_fields(|node| (node == card).then(|| "made".to_owned()));
    let member = |field: &str| back.0[field].as_object().expect("an object").clone();
    let (made, drawn) = (member(CANVAS_ITEMS_FIELD), member(CANVAS_EDGES_FIELD));
    let sorted = |of: Vec<&Value>| {
        let mut all: Vec<String> = of.into_iter().map(Value::to_string).collect();
        all.sort();
        all.join("\n").replace(".0", "")
    };
    let went = items.as_object().expect("an object");
    assert_eq!(
        sorted(made.values().collect()),
        sorted(went.values().collect())
    );
    assert_eq!(drawn.len(), 2, "an edge to nothing is not written");
    let dashed = drawn
        .values()
        .find(|edge| edge["dashed"] == true)
        .expect("the dashed one");
    assert_eq!(
        (&dashed["from"], &dashed["color"]),
        (&json!("made"), &json!("blue"))
    );
    assert_eq!(
        made[dashed["to"].as_str().expect("a name")]["kind"],
        "sticky"
    );
}

#[test]
fn another_programs_groups_become_frames_and_its_colors_the_nearest_tints() {
    let group = |id: &str, color: &str| {
        json!({"id": id, "type": "group", "x": 5e6, "y": 0, "width": 9, "height": 9,
               "color": color, "fvoci": 3})
    };
    let read: JsonCanvas = serde_json::from_value(json!({
        "nodes": [group("a", "2"), group("b", "#1e40ff"), group("c", "#ababab")],
        "edges": [{"id": "e", "fromNode": "a", "toNode": "b", "color": 7}],
    }))
    .expect("a canvas");
    let (_, whiteboard) = read.checked().expect("parted");
    let fields = whiteboard.whiteboard_fields(|_| None);
    assert_eq!(validate_view_fields(&fields), Ok(()));
    let mut frames: Vec<_> = fields.0[CANVAS_ITEMS_FIELD]
        .as_object()
        .expect("an object")
        .values()
        .map(|frame| {
            (
                frame["order"].as_u64(),
                frame["color"].clone(),
                frame["x"].clone(),
            )
        })
        .collect();
    frames.sort_by_key(|frame| frame.0);
    let edge = json!(1e6);
    assert_eq!(
        frames,
        [(0, "amber"), (1, "blue"), (2, "neutral")].map(|(order, color)| (
            Some(order),
            json!(color),
            edge.clone()
        ))
    );
}

#[test]
fn a_copy_joins_the_copies_of_its_cards_and_shows_the_page_that_went_along() {
    let (card, other, page) = (new_id(), new_id(), new_id());
    let mut fields = view_of(
        CANVAS_ITEMS_FIELD,
        json!({"w": placed(json!({"kind": "reference", "targetKind": "wiki", "targetId": page}))}),
    );
    fields.0.insert(
        CANVAS_EDGES_FIELD.to_owned(),
        json!({"e_kept": {"from": card, "to": "w"}, "e_gone": {"from": "w", "to": other}}),
    );
    let mut named: Vec<&str> = whiteboard_ids(&fields).collect();
    named.sort_unstable();
    let mut expected = [card.as_str(), other.as_str(), page.as_str()];
    expected.sort_unstable();
    assert_eq!(named, expected);
    rename_whiteboard(
        &mut fields,
        |id| (id == card).then(|| "copy".to_owned()),
        |id| (id == page).then(|| "copied".to_owned()),
    );
    assert_eq!(fields.0[CANVAS_ITEMS_FIELD]["w"]["targetId"], "copied");
    assert_eq!(
        fields.0[CANVAS_EDGES_FIELD],
        json!({"e_kept": {"from": "copy", "to": "w"}})
    );
}

/// Who may not learn of a page or a paper is sent neither, nor the arrows that join it; a
/// paper whose key looks like the identifier of a page shown is still a paper.
#[test]
fn a_whiteboard_goes_out_without_the_references_to_what_is_not_shown() {
    let (shown, hidden) = (new_id(), new_id());
    let reference = |kind: &str, target: &str| {
        placed(json!({"kind": "reference", "targetKind": kind, "targetId": target}))
    };
    let mut fields = view_of(
        CANVAS_ITEMS_FIELD,
        json!({"note": sticky(), "shown": reference("wiki", &shown),
               "hidden": reference("wiki", &hidden), "paper": reference("paper", "kim2026"),
               "alike": reference("paper", &shown)}),
    );
    fields.0.insert(
        CANVAS_EDGES_FIELD.to_owned(),
        json!({"e_1": {"from": "note", "to": "shown"}, "e_2": {"from": "hidden", "to": "note"},
               "e_3": {"from": "note", "to": "paper"}, "e_4": {"from": "alike", "to": "shown"}}),
    );
    clear_whiteboard_references_but(&mut fields, &[shown].into());
    let left = |field: &str| -> Vec<String> {
        let held = fields.0[field].as_object().expect("an object");
        held.keys().cloned().collect()
    };
    assert_eq!(left(CANVAS_ITEMS_FIELD), ["note", "shown"]);
    assert_eq!(left(CANVAS_EDGES_FIELD), ["e_1"]);
}

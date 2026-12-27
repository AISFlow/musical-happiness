//! A mark is written so that the server's own reader reads it back, whatever stands on
//! either side of it, and between signs wherever they are read.

use fvoci_model::Body;
use serde_json::{Value, json};

use super::super::super::markdown_nodes;
use super::super::{Names, body_to_markdown};
use super::*;
use crate::app::body_markdown::attachments::ContainerAttachments;

const B: &[&str] = &["bold"];
const I: &[&str] = &["italic"];
const S: &[&str] = &["strike"];

/// The mark named `name`, a link's target apart.
fn mark(name: &str) -> Value {
    if name == "link" {
        json!({"type": "link", "attrs": {"href": "https://a.example/"}})
    } else {
        json!({"type": name})
    }
}

/// `pieces` as the inline nodes of a line: each text with its marks, `/` a line's break.
fn nodes_of(pieces: &[(&str, &[&str])]) -> Value {
    pieces
        .iter()
        .map(|&(text, marks)| {
            let marks: Vec<Value> = marks.iter().copied().map(mark).collect();
            match (text, marks.is_empty()) {
                ("/", _) => json!({"type": "hardBreak"}),
                (_, true) => json!({"type": "text", "text": text}),
                (_, false) => json!({"type": "text", "text": text, "marks": marks}),
            }
        })
        .collect()
}

fn written(block: &Value) -> String {
    let body = Body::parse(json!({"type": "doc", "content": [block]}))
        .expect("a body")
        .expect("not empty");
    let written = body_to_markdown(&body, &Names::default());
    assert_eq!(written.complex.len(), 0, "{:?}", written.complex);
    written.markdown
}

/// Each letter of the texts in `node`, a line's break as one, with the marks it has: a space
/// with no emphasis, which is written without it at the edge of a text.
fn letters(node: &Value, out: &mut Vec<(char, Vec<String>)>) {
    let mut marks: Vec<String> = node["marks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|mark| mark["type"].as_str().expect("a mark").to_owned())
        .collect();
    marks.sort();
    if node["type"] == "hardBreak" {
        out.push(('\n', marks));
    } else if let Some(text) = node["text"].as_str() {
        let plain: Vec<String> = marks
            .iter()
            .filter(|mark| *mark == "link")
            .cloned()
            .collect();
        out.extend(text.chars().map(|letter| {
            let marks = if letter == ' ' { &plain } else { &marks };
            (letter, marks.clone())
        }));
    }
    for child in node["content"].as_array().into_iter().flatten() {
        letters(child, out);
    }
}

/// Checks that `block`, written, is read back as it is. Returns what is written.
fn told(block: &Value) -> String {
    let markdown = written(block);
    let read = markdown_nodes(&ContainerAttachments::default(), &markdown, "markdown")
        .expect("the Markdown reads");
    let (mut had, mut has) = (Vec::new(), Vec::new());
    letters(block, &mut had);
    for node in &read {
        assert_eq!(node.0["type"], block["type"], "{markdown}");
        letters(&node.0, &mut has);
    }
    assert_eq!(has, had, "{markdown}");
    markdown
}

fn paragraph(pieces: &[(&str, &[&str])]) -> String {
    told(&json!({"type": "paragraph", "content": nodes_of(pieces)}))
}

#[test]
fn a_mark_is_a_tag_only_where_its_signs_would_not_be_read() {
    for (pieces, expected) in [
        // A sign inside, a letter outside: a particle after a word in bold.
        (&[("중요!", B), ("는", &[])][..], "<strong>중요!</strong>는"),
        (&[("중요!", I), ("는", &[])], "<em>중요!</em>는"),
        (&[("중요!", S), ("는", &[])], "<del>중요!</del>는"),
        (&[("앞", &[]), ("(a)", B)], "앞<strong>(a)</strong>"),
        // Read as they are: no tag.
        (&[("중요", B), ("는", &[])], "**중요**는"),
        (&[("중요!", B), (" 는", &[])], "**중요!** 는"),
        (&[("중요!", B), (".", &[])], "**중요!**."),
        (&[("중요!", B), ("。", &[])], "**중요!**。"),
        (&[("중요!", B)], "**중요!**"),
        (&[("중요!", B), ("/", &[]), ("는", &[])], "**중요!**\\\n는"),
        // The outermost of two whose signs are one run, which alone is not read.
        (
            &[("중요!", &["bold", "italic"]), ("는", &[])],
            "<strong>*중요!*</strong>는",
        ),
        (
            &[("a ", B), ("중요!", &["bold", "italic"]), ("는", &[])],
            "**a** <strong>*중요!*</strong>는",
        ),
        // A tag inside is a sign to the mark around it.
        (
            &[("x", &[]), ("중요!", &["bold", "italic"]), ("는", B)],
            "x<strong><em>중요!</em>는</strong>",
        ),
        (
            &[("x", &[]), ("a", &["bold", "strike"]), ("y", &[])],
            "x<strong>~~a~~</strong>y",
        ),
        // Two marks of one sign, side by side.
        (&[("a", B), ("b", I)], "<strong>a</strong>*b*"),
        // One more sign that could end the bold it is in.
        (
            &[
                ("a", &["bold", "italic"]),
                ("b", B),
                ("c", &["bold", "italic"]),
            ],
            "***a*b<em>c</em>**",
        ),
        (
            &[("a (", B), ("b", &["bold", "italic"]), (")", B)],
            "**a (*b*)**",
        ),
        // To GitHub a letter is right after the bold.
        (&[("중요!", B), ("b", S)], "<strong>중요!</strong>~~b~~"),
        // No image.
        (
            &[("중요!", &[]), ("b", &["link"])],
            "중요\\![b](https://a.example/)",
        ),
        // A mark ends inside what a link shows.
        (
            &[("중요!", &["bold", "link"]), ("는", &[])],
            "[**중요!**](https://a.example/)는",
        ),
        (
            &[("중요!", &["bold", "link"]), ("는", &["link"])],
            "[<strong>중요!</strong>는](https://a.example/)",
        ),
    ] {
        assert_eq!(paragraph(pieces), expected);
    }
}

#[test]
fn every_short_line_of_marks_is_read_back() {
    let marks: [&[&str]; 8] = [
        &[],
        B,
        I,
        S,
        &["bold", "italic"],
        &["bold", "strike"],
        &["italic", "strike"],
        &["bold", "italic", "strike"],
    ];
    let words = ["중요!", "는", "(a"];
    let pieces: Vec<(&str, &[&str])> = words
        .iter()
        .flat_map(|&word| marks.map(|marks| (word, marks)))
        .collect();
    for &first in &pieces {
        for &second in &pieces {
            for &third in &pieces {
                paragraph(&[first, second, third]);
            }
        }
    }
}

#[test]
fn a_mark_around_a_break_a_space_or_a_link_is_read_back() {
    let marks: [&[&str]; 5] = [&[], B, &["link"], &["bold", "link"], &["italic", "strike"]];
    let words = ["는", "a!", "b ", "\u{3000}c"];
    let pieces: Vec<(&str, &[&str])> = words
        .iter()
        .flat_map(|&word| marks.map(|marks| (word, marks)))
        .chain([("/", &[][..])])
        .collect();
    for &second in &pieces {
        for &third in &pieces {
            // A break of a line, or a space, at the end of a line is not written.
            paragraph(&[("x", B), second, third, ("y", &[])]);
        }
    }
}

#[test]
fn a_tag_is_read_back_wherever_a_line_of_text_is() {
    let line = nodes_of(&[
        ("중요!", B),
        ("는 | ", &[]),
        ("(a)", &["bold", "italic"]),
        ("b", &[]),
    ]);
    let paragraph = json!({"type": "paragraph", "content": line});
    let cell = |kind: &str| json!({"type": kind, "content": [paragraph]});
    let row = |kind: &str| json!({"type": "tableRow", "content": [cell(kind), cell(kind)]});
    let item = json!({"type": "listItem", "content": [paragraph]});
    for block in [
        json!({"type": "heading", "attrs": {"level": 2}, "content": line}),
        json!({"type": "blockquote", "content": [paragraph]}),
        json!({"type": "bulletList", "content": [item, item]}),
        json!({"type": "table", "content": [row("tableHeader"), row("tableCell")]}),
        json!({"type": "details", "content": [
            {"type": "detailsSummary", "content": line},
            {"type": "detailsContent", "content": [paragraph]},
        ]}),
    ] {
        let markdown = told(&block);
        assert!(markdown.contains("<strong>중요!</strong>는"), "{markdown}");
    }
}

/// Signs around nothing would be read as text.
#[test]
fn a_mark_around_nothing_is_not_written() {
    let mut line = MarkedLine::default();
    line.push("a".to_owned());
    for marks in [&[Mark::Bold, Mark::Italic][..], &[Mark::Strike]] {
        let kept = line.close_all_but(marks);
        assert_eq!(kept, 0);
        for mark in marks {
            line.open(mark.clone(), closing_mark(mark, Within::Paragraph).0);
        }
        line.push(String::new());
    }
    line.close_all_but(&[]);
    line.push("b".to_owned());
    assert_eq!(line.finish(), "ab");
}

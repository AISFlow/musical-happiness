//! What each tag of a line comes to, by the cases of the web's reader too
//! (`apps/web/tests/editor/markdown-html-marks.test.ts`): one body whoever reads it.

use fvoci_model::BodyNode;
use serde_json::{Value, json};

use super::super::super::markdown_nodes::blocks_to_body;
use super::super::{
    BodyContext, ExternalOnlyResolver, MarkdownBlocks, fvoci_markdown_to_blocks, markdown_to_blocks,
};
use crate::app::body_markdown::{Names, body_to_markdown};

fn read(markdown: &str) -> MarkdownBlocks {
    markdown_to_blocks(
        markdown,
        BodyContext::Document,
        100,
        &mut ExternalOnlyResolver,
    )
    .expect("the Markdown is read")
}

/// The texts of `blocks`, each with its marks (`bold+italic:words`); a block on its own
/// line of the answer (`|` between two), and a break of a line as `/`.
fn shown(blocks: &[BodyNode]) -> Vec<String> {
    fn texts(node: &Value, out: &mut Vec<String>) {
        match node["type"].as_str() {
            Some("text") => {
                let marks: Vec<&str> = node["marks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|mark| mark["type"].as_str())
                    .collect();
                let text = node["text"].as_str().expect("a text");
                out.push(if marks.is_empty() {
                    text.to_owned()
                } else {
                    format!("{}:{text}", marks.join("+"))
                });
            }
            Some("hardBreak") => out.push("/".to_owned()),
            _ => {
                for child in node["content"].as_array().into_iter().flatten() {
                    texts(child, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            out.push("|".to_owned());
        }
        texts(&block.0, &mut out);
    }
    out
}

/// `markdown` as it is read, a body the model takes, and how many notes it left.
fn lines(markdown: &str) -> (Vec<String>, usize) {
    let read = read(markdown);
    let shown = shown(&read.nodes);
    blocks_to_body(read.nodes).expect("a body the model takes");
    (shown, read.notices.len())
}

#[test]
fn a_bare_pair_of_tags_is_a_mark() {
    for (markdown, expected) in [
        ("<strong>중요!</strong>는", &["bold:중요!", "는"][..]),
        ("그는<em>\"예\"</em>", &["그는", "italic:\"예\""]),
        ("<del>“값”</del>이", &["strike:“값”", "이"]),
        (
            "<b>(주)</b>의 <i>'말'</i>은 <s>1.</s>이",
            &["bold:(주)", "의 ", "italic:'말'", "은 ", "strike:1.", "이"],
        ),
        ("<STRONG>a</strong><B>b</B>", &["bold:ab"]),
        (
            "<strong>가<em>나</em></strong>다",
            &["bold:가", "bold+italic:나", "다"],
        ),
        (
            "<s><i><b>가</b>나</i>다</s>",
            &["bold+italic+strike:가", "italic+strike:나", "strike:다"],
        ),
        ("<strong>*\"예\"*</strong>는", &["bold+italic:\"예\"", "는"]),
        ("**가<del>(b)</del>**", &["bold:가", "bold+strike:(b)"]),
        ("<strong>a<strong>b</strong>c</strong>d", &["bold:abc", "d"]),
        ("<em>a\\\nb</em>", &["italic:a", "/", "italic:b"]),
        ("<em>(a)</em><del>(b)</del>", &["italic:(a)", "strike:(b)"]),
        // Each in what holds a line of text of its own.
        ("## <strong>중요!</strong>는", &["bold:중요!", "는"]),
        ("- <strong>중요!</strong>는", &["bold:중요!", "는"]),
        ("> <strong>중요!</strong>는", &["bold:중요!", "는"]),
        (
            "| a |\n| --- |\n| <strong>중요!</strong>는 |",
            &["a", "bold:중요!", "는"],
        ),
        (
            "<details>\n<summary><b>더!</b>는</summary>\n\n속\n\n</details>",
            &["bold:더!", "는", "속"],
        ),
        // In a link and around one, whose mark stays the last.
        (
            "[<strong>중요!</strong>는](https://a.test/x)",
            &["bold+link:중요!", "link:는"],
        ),
        (
            "<b>가 [나](https://a.test/x)</b>다",
            &["bold:가 ", "bold+link:나", "다"],
        ),
    ] {
        assert_eq!(lines(markdown), (owned(expected), 0), "{markdown}");
    }
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|&text| text.to_owned()).collect()
}

#[test]
fn any_other_tag_is_the_text_it_is() {
    for (markdown, notes) in [
        ("<strong class=\"x\">a</strong>", 2),
        ("<strong onclick=alert(1)>a</strong>", 2),
        ("<em onclick=\"alert(1)\">a</em>", 2),
        ("<strong >a</strong >", 2),
        ("<b/>a</b>", 2),
        ("<strong/>a", 1),
        ("<strong>a", 1),
        ("a</strong>", 1),
        ("</em>a<em>", 2),
        ("<strong>a</em>", 2),
        ("<strong>a</b>", 2),
        ("use <strong></strong> here", 2),
        ("a <u>u</u> <br> <span>x</span> <sub>y</sub>", 7),
        ("a <script>alert(1)</script>", 2),
        ("a <img src=x onerror=alert(1)> <style>*{}</style>", 3),
        (
            "a <a href=\"javascript:alert(1)\">b</a> <!-- <b>c</b> -->",
            3,
        ),
    ] {
        assert_eq!(lines(markdown), (owned(&[markdown]), notes), "{markdown}");
    }
}

#[test]
fn a_tag_in_code_or_after_a_backslash_is_no_tag() {
    assert_eq!(
        lines("`<strong>`a`</strong>`"),
        (owned(&["code:<strong>", "a", "code:</strong>"]), 0)
    );
    assert_eq!(
        lines("\\<strong>a\\</strong> &lt;b>c&lt;/b>"),
        (owned(&["<strong>a</strong> <b>c</b>"]), 0)
    );
    // Code between a pair keeps its one mark, as in `**`, and says so.
    assert_eq!(
        lines("<b>a `b` c</b>"),
        (owned(&["bold:a ", "code:b", "bold: c"]), 1)
    );
}

#[test]
fn a_tag_without_its_other_reaches_past_nothing() {
    for (markdown, expected, notes) in [
        (
            "<strong>a<em>b</strong>c</em>",
            &["bold:a<em>b", "c</em>"][..],
            2,
        ),
        // A pair with an attribute closes no pair around it.
        (
            "x <strong>a <strong class=\"n\">b</strong> c</strong>",
            &["x ", "bold:a <strong class=\"n\">b</strong> c"],
            2,
        ),
        (
            "<em>a <em id=\"n\">b</em>",
            &["<em>a <em id=\"n\">b</em>"],
            3,
        ),
        // What opens in a block, a cell, a link or an emphasis closes there.
        (
            "<strong>a\n\nb</strong>",
            &["<strong>a", "|", "b</strong>"],
            2,
        ),
        ("- <b>a\n- b</b>", &["<b>a", "b</b>"], 2),
        ("- <b>a\n  - b</b>", &["<b>a", "b</b>"], 2),
        ("# <b>a\nb</b>", &["<b>a", "|", "b</b>"], 2),
        ("| <b>a | b</b> |\n| --- | --- |", &["<b>a", "b</b>"], 2),
        (
            "<strong>[a</strong>](https://a.test/x)",
            &["<strong>", "link:a</strong>"],
            2,
        ),
        ("**a<em>b**c</em>", &["bold:a<em>b", "c</em>"], 2),
        ("<b>*a</b>*", &["<b>", "italic:a</b>"], 2),
        (
            "*a<b>b* c *d</b>e*",
            &["italic:a<b>b", " c ", "italic:d</b>e"],
            2,
        ),
        // The pair around an emphasis holds, whatever is left open in it.
        ("<b>*a<i>b*</b>c", &["bold+italic:a<i>b", "c"], 1),
        (
            "**a<s>b**</s> <s>c</s>",
            &["bold:a<s>b", "</s> ", "strike:c"],
            2,
        ),
    ] {
        assert_eq!(lines(markdown), (owned(expected), notes), "{markdown}");
    }
}

/// The lines of a tight item are its own, without a paragraph around them: a block between
/// two of them stays between them, and no pair reaches over it.
#[test]
fn a_block_in_a_tight_item_stays_where_it_is_and_ends_every_pair() {
    for (markdown, expected, notes) in [
        ("- a\n  # h\n  b", &["a", "h", "b"][..], 0),
        ("- <!-- c -->\n\n  b", &["<!-- c -->", "b"], 1),
        ("- <b>a\n  # h\n  b</b>", &["<b>a", "h", "b</b>"], 2),
        ("- <b>a\n  <!-- c -->\n  b</b>", &["<b>a<!-- c -->b</b>"], 3),
    ] {
        assert_eq!(lines(markdown), (owned(expected), notes), "{markdown}");
    }
}

/// Every line of up to five of these tokens, each read as the rule says it, told here
/// step by step: a closing tag and the nearest open one of its name.
#[test]
fn every_short_line_is_read_as_the_rule_says() {
    const TOKENS: [&str; 7] = ["<b>", "</b>", "<i>", "</i>", "<b x>", "가!", "<strong>"];
    fn told(line: &[usize]) -> Vec<String> {
        #[derive(Clone, Copy, PartialEq)]
        enum State {
            Open,
            Lost,
            Pair,
        }
        let name = |token: usize| match token {
            0 | 1 | 4 => Some('b'),
            2 | 3 => Some('i'),
            6 => Some('s'),
            _ => None,
        };
        let mut states = vec![State::Lost; line.len()];
        for at in 0..line.len() {
            let token = line[at];
            if matches!(token, 0 | 2 | 4 | 6) {
                states[at] = State::Open;
            } else if matches!(token, 1 | 3)
                && let Some(opened) = (0..at)
                    .rev()
                    .find(|&from| states[from] == State::Open && name(line[from]) == name(token))
            {
                for state in &mut states[opened..at] {
                    if *state == State::Open {
                        *state = State::Lost;
                    }
                }
                if line[opened] != 4 && opened + 1 < at {
                    states[opened] = State::Pair;
                    states[at] = State::Pair;
                }
            }
        }
        let (mut bold, mut italic) = (0, 0);
        let mut out: Vec<(String, String)> = Vec::new();
        for (at, &token) in line.iter().enumerate() {
            if states[at] == State::Pair {
                match token {
                    0 => bold += 1,
                    1 => bold -= 1,
                    2 => italic += 1,
                    _ => italic -= 1,
                }
                continue;
            }
            let marks = match (bold > 0, italic > 0) {
                (true, true) => "bold+italic:",
                (true, false) => "bold:",
                (false, true) => "italic:",
                (false, false) => "",
            };
            match out.last_mut() {
                Some((had, text)) if had == marks => text.push_str(TOKENS[token]),
                _ => out.push((marks.to_owned(), TOKENS[token].to_owned())),
            }
        }
        out.into_iter()
            .map(|(marks, text)| format!("{marks}{text}"))
            .collect()
    }
    for length in 1..=5 {
        for mut number in 0..TOKENS.len().pow(length) {
            let line: Vec<usize> = (0..length)
                .map(|_| {
                    let token = number % TOKENS.len();
                    number /= TOKENS.len();
                    token
                })
                .collect();
            // A word first: a tag alone on its line starts a block of HTML.
            let markdown: String = line.iter().map(|&token| TOKENS[token]).collect();
            let markdown = format!("x{markdown}");
            let mut expected = told(&line);
            match expected.first_mut() {
                Some(first) if !first.starts_with("bold") && !first.starts_with("italic") => {
                    first.insert(0, 'x');
                }
                _ => expected.insert(0, "x".to_owned()),
            }
            assert_eq!(shown(&read(&markdown).nodes), expected, "{markdown}");
        }
    }
}

#[test]
fn any_number_of_tags_is_read_in_one_pass() {
    let nest = |size: usize| format!("{}a{}", "<em>".repeat(size), "</em>".repeat(size));
    assert_eq!(lines(&nest(20_000)), (owned(&["italic:a"]), 0));
    // None of them has its other: each could be looked for among all before it.
    let strangers = format!("{}a{}", "<em>".repeat(20_000), "</del>".repeat(20_000));
    let (texts, notes) = lines(&strangers);
    assert_eq!(texts, [strangers]);
    assert_eq!(notes, 64, "the notes of one text are bounded");
}

/// The text of a tag in a body is written so that it is read as that text.
#[test]
fn a_tag_that_is_the_text_of_a_body_stays_text_when_written_and_read() {
    let text = |text: &str| json!({"type": "text", "text": text});
    let marked = json!({"type": "text", "text": "<b>c</b>", "marks": [{"type": "bold"}]});
    let line = json!([text("a <strong>b</strong> <I>x</I>"), marked]);
    let toggle = json!({"type": "details", "content": [
        {"type": "detailsSummary", "content": [text("<b>더!</b>는")]},
        {"type": "detailsContent", "content": [{"type": "paragraph", "content": line}]},
    ]});
    let nodes = vec![
        BodyNode(json!({"type": "paragraph", "content": line})),
        BodyNode(json!({"type": "heading", "attrs": {"level": 2}, "content": line})),
        BodyNode(toggle),
        BodyNode(json!({"type": "paragraph", "content": [
            text("@<b>"), {"type": "hardBreak"}, text("</b>"),
        ]})),
    ];
    let body = blocks_to_body(nodes.clone())
        .expect("a body")
        .expect("not empty");
    let written = body_to_markdown(&body, &Names::default()).markdown;
    let read = fvoci_markdown_to_blocks(&written, 100, &mut ExternalOnlyResolver).expect("read");
    assert_eq!(read.nodes, nodes, "{written}");
    assert_eq!(read.notices, []);
}

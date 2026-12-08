//! Unit tests of the readers of notes: ENML and HTML as Markdown, base64 decoded a piece
//! at a time, Bear's tags, and the outlines of Logseq and Roam.

use std::collections::HashMap;
use std::time::Duration;

use super::bear_apple::hashtags;
use super::enex_data::Decoder;
use super::enex_note::enex_time;
use super::html::{MediaRef, note_markdown};
use super::markdown_text::plain_text;
use super::outline::{Dialect, References, Referred, inline, parse_outline, render};
use super::roam::{daily_date, day_names};

fn markdown_of(html: &str) -> String {
    note_markdown(html, Duration::from_secs(5), &mut |_| None).markdown
}

#[test]
fn enml_writes_headings_lists_todos_and_tables() {
    let enml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE en-note SYSTEM "http://xml.evernote.com/pub/enml2.dtd">
<en-note><h2>Plan</h2><div><en-todo checked="true"/>Buy milk</div>
<div><en-todo/>Call *Bob*</div><ul><li>one</li><li>two<ol><li>deep</li></ol></li></ul>
<table><tr><td>a</td><td>b</td></tr><tr><td>1</td><td>2</td></tr></table>
<div><b>bold</b> and <i>it</i></div></en-note>"#;
    let markdown = markdown_of(enml);
    assert!(markdown.contains("## Plan"), "{markdown}");
    assert!(markdown.contains("- [x] Buy milk"), "{markdown}");
    assert!(markdown.contains("- [ ] Call \\*Bob\\*"), "{markdown}");
    assert!(markdown.contains("* one\n* two\n  1. deep"), "{markdown}");
    assert!(
        markdown.contains("| a | b |\n| --- | --- |\n| 1 | 2 |"),
        "{markdown}"
    );
    assert!(markdown.contains("**bold** and *it*"), "{markdown}");
}

#[test]
fn enml_keeps_encrypted_text_as_a_notice_and_media_by_hash() {
    let enml = r#"<en-note><div>see <en-media hash="ABC" type="image/png"/></div>
<en-crypt hint="pw" cipher="AES">c2VjcmV0</en-crypt><div>after</div></en-note>"#;
    let mut seen = Vec::new();
    let mut media = |media: MediaRef<'_>| {
        seen.push(media.hash.to_owned());
        Some("![pic](enex-abc.png)".to_owned())
    };
    let note = note_markdown(enml, Duration::from_secs(5), &mut media);
    assert_eq!(seen, ["ABC"]);
    assert_eq!(note.encrypted, 1);
    assert!(
        note.markdown.contains("see ![pic](enex-abc.png)"),
        "{}",
        note.markdown
    );
    assert!(note.markdown.contains("🔒"), "{}", note.markdown);
    assert!(!note.markdown.contains("c2VjcmV0"), "{}", note.markdown);
    assert!(note.markdown.ends_with("after"), "{}", note.markdown);
}

#[test]
fn html_drops_script_and_unsafe_links() {
    let markdown = markdown_of(
        r#"<p><script>alert(1)</script><a href="javascript:alert(1)">x</a>
<a href="https://example.com/a b">ok</a><img src="data:image/png;base64,AAAA"></p>"#,
    );
    assert!(!markdown.contains("alert"), "{markdown}");
    assert!(
        markdown.contains("[ok](https://example.com/a%20b)"),
        "{markdown}"
    );
    assert!(!markdown.contains("data:"), "{markdown}");
}

#[test]
fn checklists_of_evernote_ten_are_tasks() {
    let markdown = markdown_of(
        r#"<ul style="--en-todo:true;"><li style="--en-checked:true;">done</li><li style="--en-checked:false;">open</li></ul>"#,
    );
    assert_eq!(markdown, "- [x] done\n- [ ] open");
}

#[test]
fn base64_decodes_across_pieces_and_refuses_garbage() {
    let mut out = Vec::new();
    let mut decoder = Decoder::default();
    let mut sink = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        Ok(())
    };
    for piece in ["aGVs", "bG8\n gd2", "9ybGQ="] {
        decoder.push(piece.as_bytes(), &mut sink).expect("base64");
    }
    decoder.finish(&mut sink).expect("finish");
    assert_eq!(out, b"hello world");
    let mut bad = Decoder::default();
    let failed = bad
        .push(b"aGVs*G8=", &mut |_| Ok(()))
        .and_then(|()| bad.finish(&mut |_| Ok(())));
    assert!(failed.is_err());
}

#[test]
fn enex_dates_are_utc_milliseconds() {
    assert_eq!(enex_time("20240131T235959Z"), Some(1_706_745_599_000));
    assert_eq!(enex_time("yesterday"), None);
}

#[test]
fn bear_tags_nest_and_span_words() {
    let tags = hashtags(
        "# Title\nText #work/projects and #multi word tag# here.\n```\n#not\n```\nA#b c #2024",
    );
    assert_eq!(tags, ["work/projects", "multi word tag"]);
}

#[test]
fn plain_text_is_escaped_with_its_line_breaks() {
    assert_eq!(plain_text("a *b*\nc\n\nd"), "a \\*b\\*\\\nc\n\nd");
}

#[test]
fn logseq_outline_nests_and_marks_tasks() {
    let page = "title:: My Page\nalias:: Mine, [[Other]]\n\n- # Heading\n\t- TODO write\n\t  id:: 650000aa-0000-4000-8000-000000000001\n\t\t- DONE child\n- plain\n  second line";
    let outline = parse_outline(page);
    assert_eq!(outline.property("title"), Some("My Page"));
    assert_eq!(outline.blocks.len(), 4);
    assert_eq!(
        outline.blocks[1].uid.as_deref(),
        Some("650000aa-0000-4000-8000-000000000001")
    );
    let markdown = render(&outline, Dialect::Logseq, &HashMap::new());
    assert_eq!(
        markdown,
        "# Heading\n\n- [ ] write\n  - [x] child\n* plain\n  second line"
    );
}

#[test]
fn block_references_become_text_and_a_reference() {
    let mut references = References::new();
    references.insert(
        "abc123def".to_owned(),
        Referred {
            page_id: "00000000-0000-4000-8000-000000000001".to_owned(),
            text: "the *answer*".to_owned(),
        },
    );
    let text = inline(
        "see ((abc123def)) and {{embed ((abc123def))}} and ((missing)) #[[Tag Two]]",
        Dialect::Roam,
        &references,
    );
    assert_eq!(
        text,
        "see “the \\*answer\\*” [↗](00000000-0000-4000-8000-000000000001) and “the \\*answer\\*” \
         [↗](00000000-0000-4000-8000-000000000001) and ((missing)) [[Tag Two]]"
    );
    assert_eq!(
        inline(
            "an __italic__ [alias]([[Page]])",
            Dialect::Roam,
            &References::new()
        ),
        "an *italic* [[Page|alias]]"
    );
}

#[test]
fn roam_daily_titles_are_days() {
    let day = daily_date("January 31st, 2024").expect("a day");
    assert_eq!(day.to_string(), "2024-01-31");
    assert_eq!(daily_date("Project X"), None);
    assert_eq!(
        day_names(day),
        ["January 31st, 2024", "Jan 31st, 2024", "2024_01_31"]
    );
}

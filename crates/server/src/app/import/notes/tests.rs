//! Unit tests of the readers of notes: ENML and HTML as Markdown, base64 decoded a piece
//! at a time, Bear's tags, and the outlines of Logseq and Roam.

use std::collections::HashMap;
use std::io::{self, BufRead as _, BufReader};
use std::mem::size_of;
use std::time::{Duration, Instant};

use fvoci_model::{BODY_MAX_BYTES, new_id};

use super::super::held::Held;
use super::super::markdown::{BodyContext, markdown_to_blocks_with_wikilinks};
use super::super::markdown_nodes::ExternalOnlyResolver;
use super::super::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use super::bear_apple::{hashtags, split_front_matter};
use super::enex_data::Decoder;
use super::enex_metered::{MOST_HELD_BYTES as MOST_EVENT_BYTES, Metered, READ_BUFFER_BYTES};
use super::enex_note::enex_time;
use super::evernote_enex::read_enex;
use super::google_keep::read_note;
use super::html::{MediaRef, note_markdown};
use super::markdown_text::plain_text;
use super::outline::{
    Dialect, Outline, OutlineBlock, References, Referred, inline, parse_outline, plain_bytes,
    render,
};
use super::outliners::{OutlinePage, add_pages};
use super::roam::{add_roam_json, daily_date, day_names, read_roam_file};
use super::roam_json::Unread;
use super::{Exported, MOST_HELD_BYTES};
use crate::error::{AppError, Reason};

/// Room enough for every block reference.
const fn unbounded() -> usize {
    usize::MAX
}

/// The outline of `text`, within what an import holds.
fn outline_of(text: &str) -> Outline {
    parse_outline(text, &mut Held::new(MOST_HELD_BYTES)).expect("within what an import holds")
}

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
fn a_list_right_inside_a_list_nests_under_the_item_before_it() {
    // WebKit's editors (Evernote's, Apple Notes') nest a list in a list, not in an item.
    let markdown = markdown_of("<ul><li>a</li><ul><li>b</li><li>c</li></ul><li>d</li></ul>");
    assert_eq!(markdown, "* a\n  * b\n  * c\n* d");
    let markdown = markdown_of("<ol><li>one</li><ol><li>deep</li></ol><li>two</li></ol>");
    assert_eq!(markdown, "1. one\n   1. deep\n2. two");
    assert_eq!(markdown_of("<ul><ul><li>first</li></ul></ul>"), "* first");
    // An item outside any list is a bullet; a task only where Evernote marks it one.
    assert_eq!(markdown_of("<li>stray</li>"), "* stray");
    let task = markdown_of(r#"<li style="--en-checked:true;">done</li>"#);
    assert_eq!(task, "- [x] done");
}

#[test]
fn a_numbered_list_that_starts_at_zero_is_numbered_from_zero() {
    let markdown = markdown_of(r#"<ol start="0"><li>zero</li><li>one</li></ol>"#);
    assert_eq!(markdown, "0. zero\n1. one", "numbered, not bulleted");
}

#[test]
fn what_follows_an_empty_enml_element_keeps_its_blocks() {
    // HTML does not close `<en-media/>`: what follows is read as inside it.
    let enml = r#"<en-note><en-media hash="a" type="application/pdf"/><h2>Notes</h2><ul><li>a</li></ul></en-note>"#;
    let shown = "[📎 x.pdf](enex-a)".to_owned();
    let note = note_markdown(enml, Duration::from_secs(5), &mut |_| Some(shown.clone()));
    assert_eq!(note.markdown, "[📎 x.pdf](enex-a)\n\n## Notes\n\n* a");
}

#[test]
fn a_note_the_reader_stopped_in_is_said_to_be_cut() {
    let note = note_markdown("<p>text</p>", Duration::ZERO, &mut |_| None);
    assert!(note.cut, "read for no time: {:?}", note.markdown);
    assert!(!note_markdown("<p>text</p>", Duration::from_secs(5), &mut |_| None).cut);
}

#[test]
fn a_backslash_written_out_at_the_end_stays() {
    assert_eq!(markdown_of("<p>C:\\</p>"), "C:\\\\");
    assert_eq!(markdown_of("<p><b>path\\</b></p>"), "**path\\\\**");
    assert_eq!(
        markdown_of("<p>line<br></p>"),
        "line",
        "a break at the end goes"
    );
}

#[test]
fn front_matter_is_only_what_reads_as_one() {
    let note = "---\nAgenda\n- item\n\n---\nNotes";
    assert_eq!(
        split_front_matter(note),
        (None, note),
        "a rule, not front matter"
    );
    let yaml = "---\ntitle: \"Real\"\ntags:\n  - a\n- b\n# note\n...\nBody";
    assert_eq!(split_front_matter(yaml), (Some("Real".to_owned()), "Body"));
    let unclosed = "---\ntitle: X\n----\nrest";
    assert_eq!(split_front_matter(unclosed), (None, unclosed));
}

#[test]
fn properties_past_the_first_block_and_in_code_stay_as_text() {
    let outline = outline_of(
        "- first\n- Read paper\n  tags:: research, ml\n  id:: 650000aa\n- ```\n  id:: kept\n  ```",
    );
    assert_eq!(outline.blocks[1].text, "Read paper\ntags:: research, ml");
    assert_eq!(outline.blocks[1].uid.as_deref(), Some("650000aa"));
    assert_eq!(outline.blocks[2].text, "```\nid:: kept\n```");
    assert!(outline.property("tags").is_none(), "no page tags");
}

#[test]
fn nested_tables_are_written_once_each() {
    let depth = 16;
    let html = format!(
        "{}deep{}",
        "<table><tr><td>".repeat(depth),
        "</td></tr></table>".repeat(depth)
    );
    let markdown = markdown_of(&html);
    // The tables inside a cell are its text: Markdown's tables do not nest.
    assert_eq!(markdown, "| deep |\n| --- |");
}

#[test]
fn a_note_that_writes_more_than_a_body_holds_is_cut() {
    // Each media element a sibling (HTML does not close `<en-media/>` itself), each
    // written as a kilobyte: forty megabytes in all, were nothing cut.
    let html = format!(
        "<en-note>{}</en-note>",
        "<en-media hash=\"a\"></en-media>".repeat(40_000)
    );
    let shown = format!("[{}](enex-a)", "n".repeat(1024));
    let note = note_markdown(&html, Duration::from_secs(30), &mut |_| Some(shown.clone()));
    assert!(
        note.markdown.len() < 3 * BODY_MAX_BYTES,
        "cut near twice what a body holds, not at {} bytes",
        note.markdown.len()
    );
    assert!(note.markdown.starts_with(&shown), "the first part is kept");
    assert!(note.cut, "and the note is said to be cut");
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
fn base64_refuses_padding_past_its_group_without_holding_it() {
    let mut out = Vec::new();
    let mut decoder = Decoder::default();
    let mut sink = |bytes: &[u8]| {
        out.extend_from_slice(bytes);
        Ok(())
    };
    // Padding split across pieces still ends its group.
    decoder.push(b"QUJDQQ=", &mut sink).expect("base64");
    decoder
        .push(b"=\n", &mut sink)
        .expect("the padding's last letter");
    let padding = vec![b'='; 64 * 1024];
    let refused = decoder.push(&padding, &mut sink);
    assert!(refused.is_err(), "a `=` past the padded group is refused");
    decoder.finish(&mut sink).expect("finish");
    assert_eq!(out, b"ABCA");
}

#[tokio::test]
async fn enex_tags_past_the_most_a_note_has_are_counted_not_kept() {
    let tags: Vec<String> = (0..5_000).map(|n| format!("<tag>t{n}</tag>")).collect();
    let tags = tags.concat();
    let enex = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<en-export><note><title>Tagged</title>\
         <content><![CDATA[<en-note>x</en-note>]]></content><tag>t1</tag>{tags}</note></en-export>"
    );
    let path = std::env::temp_dir().join(format!("fvoci-enex-tags-{}.enex", new_id()));
    std::fs::write(&path, enex).expect("write the .enex");
    let deadline = Instant::now() + Duration::from_secs(60);
    let read = read_enex(&path, &BundleLimits::default(), deadline).await;
    std::fs::remove_file(&path).expect("remove the .enex");
    let exported = read.expect("the .enex is read");
    let tags = &exported.notes[0].tags;
    assert_eq!(tags.len(), 99, "the first 100, one of them twice: {tags:?}");
    assert_eq!(tags[..2], ["t1", "t0"]);
    assert_eq!(
        tags.last().map(String::as_str),
        Some("t98"),
        "none past the 100th"
    );
    assert!(
        exported.summary.warnings.iter().any(|warning| {
            warning.code == ImportWarningCode::ContentTruncated
                && warning.reason.contains("4901 tags")
        }),
        "{:?}",
        exported.summary.warnings
    );
}

/// What an `.enex` of one note says before its content's part (`<![CDATA[`), and in it
/// before and after the content: the part holds 31 bytes more than its content.
const BEFORE_PART: &str =
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<en-export><note><title>Long</title><content>";
const PART_BYTES_PAST_CONTENT: usize = "<![CDATA[<en-note></en-note>]]>".len();

/// An `.enex` of one note whose content is `bytes` long, read.
async fn enex_of_content(bytes: usize) -> Result<Exported, AppError> {
    enex_of_part(bytes, 0).await
}

/// An `.enex` of one note whose content is `bytes` long, `pad` spaces before the note,
/// read.
async fn enex_of_part(bytes: usize, pad: usize) -> Result<Exported, AppError> {
    let content = "a".repeat(bytes);
    let (start, note) = BEFORE_PART.split_at(BEFORE_PART.find("<note>").unwrap_or(0));
    let enex = format!(
        "{start}{}{note}<![CDATA[<en-note>{content}</en-note>]]></content></note></en-export>",
        " ".repeat(pad)
    );
    let path = std::env::temp_dir().join(format!("fvoci-enex-part-{}.enex", new_id()));
    std::fs::write(&path, enex).expect("write the .enex");
    let deadline = Instant::now() + Duration::from_secs(60);
    let read = read_enex(&path, &BundleLimits::default(), deadline).await;
    std::fs::remove_file(&path).expect("remove the .enex");
    read
}

/// A part of an `.enex` held whole, here a note's content, may not pass 32 MiB: past
/// that the import is refused with 413 `archive_entry_too_large`, though the part ends
/// within the read that passed it.
#[tokio::test]
async fn an_enex_part_past_what_is_held_at_once_refuses_the_import() {
    let most = 32 * 1024 * 1024;
    let within = enex_of_content(most - 1024).await;
    assert!(within.is_ok(), "a part within 32 MiB is read");
    let error = enex_of_content(most + 1)
        .await
        .expect_err("a part past 32 MiB is refused");
    assert_eq!(error.status(), 413, "{error}");
    assert_eq!(
        error.reason(),
        Some(Reason::ArchiveEntryTooLarge),
        "{error}"
    );
}

/// A part of the most bytes is read, and one a byte longer refused, whether the part ends
/// inside a read of the file or at its last byte, where what shows its end is in the
/// next read.
#[tokio::test]
async fn an_enex_part_is_held_to_its_most_byte_inside_a_read_and_at_its_end() {
    let content = MOST_EVENT_BYTES - PART_BYTES_PAST_CONTENT;
    let at_end_of_a_read = READ_BUFFER_BYTES - BEFORE_PART.len() % READ_BUFFER_BYTES;
    for pad in [0, at_end_of_a_read] {
        let within = enex_of_part(content, pad).await;
        assert!(
            within.is_ok(),
            "a part of the most bytes is read ({pad} before)"
        );
        let past = enex_of_part(content + 1, pad)
            .await
            .expect_err("a part a byte past the most is refused");
        assert_eq!(past.status(), 413, "{past} ({pad} before)");
        assert_eq!(past.reason(), Some(Reason::ArchiveEntryTooLarge), "{past}");
    }
}

/// What a read of an `.enex` shows of the file is what the event being read may still
/// hold and the one byte that shows where it ends: no more of the read is appended to
/// it, and nothing once that byte is taken.
#[test]
fn a_read_of_an_enex_shows_no_more_than_its_event_has_room_for() {
    let bytes = vec![b'a'; 2 * READ_BUFFER_BYTES];
    let mut input = Metered {
        inner: BufReader::with_capacity(READ_BUFFER_BYTES, bytes.as_slice()),
        held: MOST_EVENT_BYTES - 10,
        taken: 0,
    };
    let shown = input.fill_buf().expect("room is left").len();
    assert_eq!(shown, 11, "the 10 bytes of room and the one past them");
    input.consume(shown);
    let refused = input
        .fill_buf()
        .expect_err("the event holds one byte past the most");
    assert_eq!(refused.kind(), io::ErrorKind::FileTooLarge);
    input.held = 0;
    let next = input.fill_buf().expect("the next event has room").len();
    assert_eq!(next, READ_BUFFER_BYTES - 11, "the rest of the read");
}

#[tokio::test]
async fn a_file_an_enex_note_shows_and_lacks_is_said_so() {
    let enex = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<en-export><note><title>Lacking</title>\
         <content><![CDATA[<en-note>x<en-media hash=\"0123\" type=\"image/png\"/></en-note>]]></content>\
         </note></en-export>";
    let path = std::env::temp_dir().join(format!("fvoci-enex-missing-{}.enex", new_id()));
    std::fs::write(&path, enex).expect("write the .enex");
    let deadline = Instant::now() + Duration::from_secs(60);
    let read = read_enex(&path, &BundleLimits::default(), deadline).await;
    std::fs::remove_file(&path).expect("remove the .enex");
    let warnings = read.expect("the .enex is read").summary.warnings;
    let missing = warnings
        .iter()
        .filter(|warning| warning.code == ImportWarningCode::MissingLocalAsset);
    assert_eq!(missing.count(), 1, "{warnings:?}");
}

#[tokio::test]
async fn an_enex_is_one_export_and_nothing_after_it() {
    let note = "<note><title>N</title><content><![CDATA[<en-note>x</en-note>]]></content></note>";
    let enex = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<en-export>{note}</en-export><en-export>{note}</en-export>"
    );
    let path = std::env::temp_dir().join(format!("fvoci-enex-roots-{}.enex", new_id()));
    std::fs::write(&path, enex).expect("write the .enex");
    let deadline = Instant::now() + Duration::from_secs(60);
    let read = read_enex(&path, &BundleLimits::default(), deadline).await;
    std::fs::remove_file(&path).expect("remove the .enex");
    let notes = read.map(|exported| exported.notes.len());
    assert!(notes.is_err(), "an XML document has one root: {notes:?}");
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
    let outline = outline_of(page);
    assert_eq!(outline.property("title"), Some("My Page"));
    assert_eq!(outline.blocks.len(), 4);
    assert_eq!(
        outline.blocks[1].uid.as_deref(),
        Some("650000aa-0000-4000-8000-000000000001")
    );
    let markdown = render(&outline, Dialect::Logseq, &HashMap::new(), usize::MAX).markdown;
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
            page_id: "00000000-0000-4000-8000-000000000001".into(),
            text: "the *answer*".to_owned(),
        },
    );
    let text = inline(
        "see ((abc123def)) and {{embed ((abc123def))}} and ((missing)) #[[Tag Two]]",
        Dialect::Roam,
        &references,
        &mut unbounded(),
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
            &References::new(),
            &mut unbounded(),
        ),
        "an *italic* [[Page|alias]]"
    );
}

#[test]
fn roam_marks_leave_code_and_addresses_as_written() {
    let text = "```python\ndef __init__(self):\n    return a ^^ b ^^ c```\n\
                an __italic__ word, `a __b__ c` and ((x)) at https://example.com/a__b__c \
                or [x](https://e.com/__y__)";
    let out = inline(text, Dialect::Roam, &References::new(), &mut unbounded());
    assert_eq!(
        out,
        "```python\ndef __init__(self):\n    return a ^^ b ^^ c```\n\
         an *italic* word, `a __b__ c` and ((x)) at https://example.com/a__b__c \
         or [x](https://e.com/__y__)"
    );
    let after = inline(
        "```js x```\n__after__ ((x))",
        Dialect::Roam,
        &References::new(),
        &mut unbounded(),
    );
    assert_eq!(
        after, "```js x```\n*after* ((x))",
        "a fence closed on its line"
    );
}

#[test]
fn a_span_of_code_is_closed_only_by_a_run_of_as_many_backticks() {
    let roam = |text: &str| inline(text, Dialect::Roam, &References::new(), &mut unbounded());
    assert_eq!(
        roam("`` __a__ ` #[[t]] `` __b__"),
        "`` __a__ ` #[[t]] `` *b*",
        "one span, which holds a backtick"
    );
    assert_eq!(
        roam("a ` __c__ `` d"),
        "a ` *c* `` d",
        "runs of two lengths, each with none as long after it: no code"
    );
    // Runs of 1, 2, … backticks, each of its own length: none is code, and each is
    // looked at once.
    let runs = (1..2_000).fold(String::new(), |mut runs, n| {
        runs.push_str(&"`".repeat(n));
        runs.push_str(" __x__ ");
        runs
    });
    assert_eq!(
        roam(&runs),
        runs.replace("__x__", "*x*"),
        "no run closes another"
    );
}

#[test]
fn a_block_dense_with_backticks_keeps_its_code_as_written() {
    let dense = "`__a__` __b__ ".repeat(50_000);
    let out = inline(&dense, Dialect::Roam, &References::new(), &mut unbounded());
    assert_eq!(out, "`__a__` *b* ".repeat(50_000));
    let open = "`a".repeat(50_000);
    let out = inline(&open, Dialect::Roam, &References::new(), &mut unbounded());
    assert_eq!(
        out, open,
        "spans of code, and a backtick left open at the end"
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

/// A block of 80 emoji, which a reference shows whole.
fn referring_to_emoji() -> References {
    let mut references = References::new();
    references.insert(
        "a".to_owned(),
        Referred {
            page_id: "00000000-0000-4000-8000-000000000001".into(),
            text: "😀".repeat(80),
        },
    );
    references
}

#[test]
fn block_references_past_the_room_of_a_page_are_left_as_written() {
    let page = format!("- {}", "((a))".repeat(100_000));
    let outline = outline_of(&page);
    let most = page.len() + 64 * 1024;
    let rendered = render(&outline, Dialect::Logseq, &referring_to_emoji(), most);
    let markdown = &rendered.markdown;
    assert!(rendered.cut, "said to be cut");
    assert!(
        markdown.len() <= most + 2,
        "{} bytes of at most {most}",
        markdown.len()
    );
    assert!(markdown.starts_with("* “😀"), "the first are shown");
    assert!(markdown.ends_with("((a))((a))"), "the rest are as written");
}

#[test]
fn deep_blocks_of_many_lines_are_cut_at_the_most_a_page_is() {
    let nested: Vec<String> = (0..13)
        .map(|depth| format!("{}- {depth}\n", "\t".repeat(depth)))
        .collect();
    let nested = nested.concat();
    let page = format!("{nested}{}", "x\n".repeat(200_000));
    let outline = outline_of(&page);
    let most = 256 * 1024;
    let rendered = render(&outline, Dialect::Logseq, &References::new(), most);
    assert!(rendered.cut, "said to be cut");
    let length = rendered.markdown.len();
    assert!(
        length < most + 64,
        "{length} bytes, from {} read",
        page.len()
    );
}

#[test]
fn the_pages_of_an_export_grow_by_no_more_than_its_room() {
    let pages: Vec<OutlinePage> = (0..2)
        .map(|n| OutlinePage {
            title: format!("Page {n}"),
            outline: outline_of(&format!("- block\n  id:: a\n- {}", "((a))".repeat(10_000))),
            ..OutlinePage::default()
        })
        .collect();
    let plain: usize = pages.iter().map(|page| plain_bytes(&page.outline)).sum();
    let room = 100 * 1024;
    let mut exported = Exported::new(ImportFormat::Logseq);
    exported.growth = room;
    add_pages(&mut exported, pages, Dialect::Logseq).expect("within what an import holds");
    let written: usize = exported.notes.iter().map(|note| note.markdown.len()).sum();
    assert!(
        written <= plain + room,
        "{written} bytes, {plain} of them plain"
    );
    let cut = exported.summary.warnings.iter();
    let cut = cut.filter(|warning| warning.code == ImportWarningCode::ContentTruncated);
    assert_eq!(cut.count(), 2, "{:?}", exported.summary.warnings);
}

#[tokio::test]
async fn a_roam_file_is_read_within_the_deadline() {
    let path = std::env::temp_dir().join(format!("fvoci-roam-{}.json", new_id()));
    std::fs::write(
        &path,
        r#"[{"title":"Page","children":[{"string":"text"}]}]"#,
    )
    .expect("write the export");
    let limits = BundleLimits::default();
    let late = read_roam_file(&path, &limits, Instant::now()).await;
    let read = read_roam_file(&path, &limits, Instant::now() + Duration::from_secs(60)).await;
    std::fs::remove_file(&path).expect("remove the export");
    assert!(late.is_err(), "past the deadline it is refused");
    assert_eq!(read.expect("within it, read").notes.len(), 1);
}

/// The nodes of `kind` in the body `markdown` makes, as the import converts it.
fn converted(markdown: &str, kind: &str) -> Vec<serde_json::Value> {
    let made = markdown_to_blocks_with_wikilinks(
        markdown,
        BodyContext::Document,
        32,
        &mut ExternalOnlyResolver,
    )
    .expect("converted");
    let mut found = Vec::new();
    let mut stack: Vec<&serde_json::Value> = made.nodes.iter().map(|node| &node.0).collect();
    while let Some(node) = stack.pop() {
        if node["type"] == kind {
            found.push(node.clone());
        }
        if let Some(children) = node["content"].as_array() {
            stack.extend(children);
        }
    }
    found
}

#[test]
fn a_list_under_a_task_is_its_child_where_the_converter_reads_it() {
    let html = r#"<ul style="--en-todo:true;"><li style="--en-checked:false;">a</li>
<ul style="--en-todo:true;"><li style="--en-checked:true;">b</li></ul></ul>"#;
    let markdown = markdown_of(html);
    assert_eq!(markdown, "- [ ] a\n  - [x] b");
    let items = converted(&markdown, "taskItem");
    assert_eq!(items.len(), 2, "two tasks, not one: {items:?}");
    let checked: Vec<bool> = items
        .iter()
        .map(|i| i["attrs"]["checked"] == true)
        .collect();
    assert!(checked.contains(&true), "b keeps its done state: {items:?}");
    let nested = items.iter().find(|item| item["attrs"]["checked"] == false);
    let nested = nested
        .and_then(|item| item["content"].as_array())
        .expect("a");
    assert!(
        nested.iter().any(|node| node["type"] == "taskList"),
        "b is under a: {nested:?}"
    );
    // What follows a task's first line stands where its text does, not as code.
    let markdown = markdown_of(r#"<ul style="--en-todo:true;"><li><p>a</p><p>more</p></li></ul>"#);
    assert_eq!(markdown, "- [ ] a\n\n  more");
    assert!(converted(&markdown, "codeBlock").is_empty(), "{markdown:?}");
}

#[test]
fn what_the_reader_read_before_it_stopped_is_written() {
    // Elements open past what the reader keeps: it stops there.
    let html = format!("<p>first</p>{}", "<div>".repeat(1_000));
    let note = note_markdown(&html, Duration::from_secs(5), &mut |_| None);
    assert!(note.cut, "said to be cut");
    assert_eq!(note.markdown, "first", "what was read is kept");
}

#[test]
fn a_bar_in_the_code_or_address_of_a_cell_stays_in_its_cell() {
    let html = r#"<table><tr><th>h</th></tr><tr><td><code>a|b</code> <a href="https://e.com/?q=a|b">x|y</a></td></tr></table>"#;
    let markdown = markdown_of(html);
    assert_eq!(
        markdown,
        "| h |\n| --- |\n| `a\\|b` [x\\|y](https://e.com/?q=a\\|b) |"
    );
    let cells = converted(&markdown, "tableCell");
    assert_eq!(cells.len(), 1, "one cell under the one head: {cells:?}");
    let text: String = cells[0]["content"][0]["content"]
        .as_array()
        .expect("the cell's text")
        .iter()
        .filter_map(|node| node["text"].as_str())
        .collect();
    assert_eq!(text, "a|b x|y", "{cells:?}");
}

#[test]
fn a_fence_is_closed_by_its_own_letter_at_least_as_long() {
    let outline = outline_of("- ````\n  ```\n  id:: kept\n  ````\n- ~~~\n  - not a block\n  ~~~");
    assert_eq!(outline.blocks.len(), 2, "{:?}", outline.blocks);
    assert_eq!(outline.blocks[0].text, "````\n```\nid:: kept\n````");
    assert_eq!(outline.blocks[0].uid, None, "a line of code is no property");
    assert_eq!(outline.blocks[1].text, "~~~\n- not a block\n~~~");
    // Backticks that open no fence, their run closed within the line.
    let spans = outline_of("- ```x``` tail\n  id:: a\n- next");
    assert_eq!(spans.blocks.len(), 2, "{:?}", spans.blocks);
    assert_eq!(
        spans.blocks[0].uid.as_deref(),
        Some("a"),
        "the property is read"
    );
    let out = inline(
        "````\n```\n__a__\n````\n__b__",
        Dialect::Roam,
        &References::new(),
        &mut unbounded(),
    );
    assert_eq!(out, "````\n```\n__a__\n````\n*b*");
}

#[test]
fn an_outline_is_refused_once_its_blocks_and_lines_hold_more_than_its_room() {
    // Each block takes its own size and its text: a hundred fit a room of that, not 101.
    let most = 100 * (size_of::<OutlineBlock>() + 1);
    let outline = parse_outline(&"- a\n".repeat(100), &mut Held::new(most));
    assert_eq!(outline.expect("within the room").blocks.len(), 100);
    let refused = parse_outline(&"- a\n".repeat(101), &mut Held::new(most));
    assert_eq!(refused.expect_err("past the room").status(), 413);
    // Empty blocks, bare lines and the lines of one block are each taken as read.
    let one_block = format!("- a\n{}", "  b\n".repeat(100_000));
    let lines = ["-\n", "\n"].map(|line| line.repeat(100_000));
    for page in lines.iter().chain([&one_block]) {
        let refused = parse_outline(page, &mut Held::new(64 * 1024));
        let refused = refused.expect_err("past the room");
        assert_eq!(refused.status(), 413, "{refused}");
    }
}

#[test]
fn a_roam_export_is_refused_as_it_is_read_once_it_holds_more_than_its_room() {
    // Past the room after a few blocks; what follows is not even JSON, and is not read.
    let json = format!(
        r#"[{{"title":"p","children":[{}{{}}]}}] not JSON"#,
        "{},".repeat(1_000)
    );
    let mut exported = Exported::new(ImportFormat::Roam);
    exported.held = Held::new(16 * size_of::<OutlineBlock>());
    let read = add_roam_json(&mut exported, json.as_bytes(), 120, 10_000);
    assert!(
        matches!(&read, Err(Unread::Refused(error)) if error.status() == 413),
        "{read:?}"
    );
    assert!(exported.notes.is_empty(), "nothing added");
    // Past the pages an import makes, before they are held.
    let pages = format!("[{}{{}}] not JSON", "{},".repeat(20));
    let mut exported = Exported::new(ImportFormat::Roam);
    let read = add_roam_json(&mut exported, pages.as_bytes(), 120, 10);
    assert!(matches!(read, Err(Unread::Refused(_))), "{read:?}");
    // A JSON that is not Roam's is told apart from one too large.
    let mut exported = Exported::new(ImportFormat::Roam);
    let read = add_roam_json(&mut exported, br#"{"pages": 1}"#, 120, 10);
    assert!(matches!(read, Err(Unread::NotRoam(_))), "{read:?}");
}

#[test]
fn a_keep_note_keeps_the_first_of_what_it_lists_and_says_so() {
    let attachments = vec![serde_json::json!({}); 2_000];
    let labels: Vec<serde_json::Value> = (0..100)
        .map(|n| serde_json::json!({ "name": format!("l{n}") }))
        .collect();
    let note = serde_json::json!({
        "title": "Many", "textContent": "x", "attachments": attachments, "labels": labels,
    });
    let mut exported = Exported::new(ImportFormat::Keep);
    read_note(&mut exported, "Keep/many.json", &note.to_string(), 64).expect("read");
    let [note] = exported.notes.as_slice() else {
        panic!("one note: {:?}", exported.notes);
    };
    assert_eq!(note.markdown.matches("[📎 ").count(), 1_000, "files kept");
    assert_eq!(note.tags.len(), 64, "labels kept");
    let warnings = &exported.summary.warnings;
    let cut = warnings
        .iter()
        .filter(|w| w.code == ImportWarningCode::ContentTruncated);
    assert_eq!(cut.count(), 1, "{warnings:?}");
    // Its text is written to the most a note is, and the notes of an export to what an
    // import holds.
    let long = serde_json::json!({ "textContent": "*".repeat(BODY_MAX_BYTES + 1) });
    let mut exported = Exported::new(ImportFormat::Keep);
    read_note(&mut exported, "Keep/long.json", &long.to_string(), 64).expect("read");
    assert!(
        exported.notes[0].markdown.len() <= 2 * BODY_MAX_BYTES,
        "written to the most"
    );
    let warnings = &exported.summary.warnings;
    assert!(
        warnings
            .iter()
            .any(|w| w.code == ImportWarningCode::ContentTruncated)
    );
    exported.held = Held::new(1024);
    let refused = read_note(&mut exported, "Keep/long.json", &long.to_string(), 64);
    assert_eq!(refused.expect_err("past what is held").status(), 413);
}

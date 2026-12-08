use super::*;
use crate::refusal::Refusals;

#[test]
fn the_words_of_the_reader_read_back_as_written() {
    for kind in [ReaderSourceKind::Clip, ReaderSourceKind::Rss] {
        assert_eq!(kind.as_str().parse::<ReaderSourceKind>(), Ok(kind));
    }
    for color in [
        HighlightColor::Yellow,
        HighlightColor::Green,
        HighlightColor::Blue,
        HighlightColor::Pink,
    ] {
        assert_eq!(color.as_str().parse::<HighlightColor>(), Ok(color));
    }
    assert!("Yellow".parse::<HighlightColor>().is_err());
    assert_eq!("archive".parse::<ReaderView>(), Ok(ReaderView::Archive));
    assert!("trash".parse::<ReaderView>().is_err());
}

#[test]
fn an_address_is_trimmed_and_bounded_and_tags_are_each_once() {
    let clip = ClipReaderUrl {
        url: "  https://example.com/a  ".to_owned(),
        tags: vec![" rust ".to_owned(), "rust".to_owned(), String::new()],
    };
    let (url, tags) = clip.check().expect("checked");
    assert_eq!(url, "https://example.com/a");
    assert_eq!(tags, ["rust"]);

    for url in [
        "",
        "   ",
        "https://example.com/a b",
        "https://example.com/\u{7}",
    ] {
        let clip = ClipReaderUrl {
            url: url.to_owned(),
            tags: Vec::new(),
        };
        assert!(clip.check().is_err(), "{url:?}");
    }
    let long = ClipReaderUrl {
        url: format!("https://example.com/{}", "a".repeat(URL_MAX_CHARS)),
        tags: Vec::new(),
    };
    assert!(long.check().is_err());

    let mut refused = Refusals::new();
    let many: Vec<String> = (0..11).map(|n| format!("t{n}")).collect();
    let _ = check_tags(&many, "tags", &mut refused);
    assert!(!refused.is_empty(), "at most ten tags");
    let mut refused = Refusals::new();
    let _ = check_tags(&["two words".to_owned()], "tags", &mut refused);
    assert!(!refused.is_empty(), "a tag has no spaces");
}

#[test]
fn a_highlight_has_a_passage_and_offsets_in_order() {
    let ok = CreateReaderHighlight {
        quote_text: "  a passage  ".to_owned(),
        note: "why\r\nit matters".to_owned(),
        color: None,
        start_offset: 3,
        end_offset: 12,
    }
    .check()
    .expect("checked");
    assert_eq!(ok.quote_text, "a passage");
    assert_eq!(ok.note, "why\nit matters");
    assert_eq!(ok.color, HighlightColor::Yellow);

    let refusals = |quote: &str, start: u32, end: u32| {
        CreateReaderHighlight {
            quote_text: quote.to_owned(),
            note: String::new(),
            color: Some(HighlightColor::Pink),
            start_offset: start,
            end_offset: end,
        }
        .check()
        .is_err()
    };
    assert!(refusals(" ", 0, 1));
    assert!(refusals("x", 5, 5));
    assert!(
        !refusals("x", 109_900, 109_950),
        "non-BMP UTF-16 offsets fit"
    );
    assert!(!refusals("x", 199_990, OFFSET_MAX_UTF16));
    assert!(refusals("x", 0, OFFSET_MAX_UTF16 + 1));
    assert!(refusals(&"x".repeat(QUOTE_MAX_CHARS + 1), 0, 1));
    assert!(refusals("a\u{0}b", 0, 1));
    let note = PatchReaderHighlight {
        note: Some("n".repeat(NOTE_MAX_CHARS + 1)),
        color: None,
    };
    assert!(note.check().is_err());
}

#[test]
fn a_cursor_reads_back_and_nothing_else_is_one() {
    let cursor = ReaderItemCursor {
        created_at: 1_733_650_000_000,
        id: crate::new_id(),
    };
    assert_eq!(ReaderItemCursor::parse(&cursor.to_text()), Some(cursor));
    for text in [
        "",
        "_",
        "12_x",
        "-1_0190c7a8-0000-7000-8000-000000000000",
        "abc",
    ] {
        assert_eq!(ReaderItemCursor::parse(text), None, "{text:?}");
    }
}

#[test]
fn a_search_is_its_words_each_once_and_bounded() {
    assert_eq!(
        check_search(" 환불  규정 환불 ").expect("words"),
        ["환불", "규정"]
    );
    assert_eq!(check_search("").expect("none"), Vec::<String>::new());
    assert!(check_search("a b c d e f g h i").is_err());
    assert!(check_search(&"x".repeat(SEARCH_MAX_CHARS + 1)).is_err());
}

#[test]
fn a_plain_line_is_one_line_cut_to_its_length() {
    assert_eq!(plain_line("  a\n\tb  c ", 100), "a b c");
    assert_eq!(plain_line("abc def", 4), "abc");
    assert_eq!(plain_line("abc def", 5), "abc d");
    assert_eq!(plain_line("한글 제목", 2), "한글");
    let mut refused = Refusals::new();
    assert_eq!(check_folder(" 뉴스  레터 ", &mut refused), "뉴스 레터");
    assert!(refused.is_empty());
    let patch = PatchReaderFeed {
        title: Some("  ".to_owned()),
        folder: None,
    };
    assert!(patch.check().is_err());
}

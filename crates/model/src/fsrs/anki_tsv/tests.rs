use super::*;

#[test]
fn round_trips_qa_and_cloze_cards_with_and_without_bom() {
    let tags_a = vec!["math".to_owned(), "calculus".to_owned()];
    let tags_b = vec!["biology".to_owned()];
    let exported = format_anki_tsv(
        &[
            ExportableFsrsCard {
                card_kind: FsrsCardKind::Qa,
                front: "Derivative of $\\sin x$?",
                back: "$\\cos x$\nSecond line",
                cloze_index: 1,
                tags: &tags_a,
            },
            ExportableFsrsCard {
                card_kind: FsrsCardKind::Cloze,
                front: "Mitochondria produce {{c1::ATP}} via {{c2::oxidative phosphorylation}}.",
                back: "Chapter 4",
                cloze_index: 2,
                tags: &tags_b,
            },
        ],
        TsvBom::WithBom,
    );
    assert!(exported.starts_with(UTF8_BOM));

    let parsed = parse_anki_tsv(&exported, None).expect("round-trip parses");
    assert_eq!(parsed.skipped_count, 0);
    assert_eq!(parsed.cards.len(), 2);
    assert_eq!(parsed.cards[0].card_kind, FsrsCardKind::Qa);
    assert_eq!(parsed.cards[0].front, "Derivative of $\\sin x$?");
    assert_eq!(parsed.cards[0].back, "$\\cos x$\nSecond line");
    assert_eq!(parsed.cards[0].tags, tags_a);
    assert_eq!(parsed.cards[1].card_kind, FsrsCardKind::Cloze);
    assert_eq!(parsed.cards[1].cloze_index, 2);
    assert_eq!(parsed.cards[1].back, "Chapter 4");
    assert_eq!(parsed.cards[1].tags, tags_b);
}

#[test]
fn sanitizes_html_scripts_and_preserves_math_inequalities() {
    let tsv = "<b>What</b> is <script>alert(1)</script> $x < 5$?<img src=x onerror=alert(2)>\tLine 1<br/>Line 2 &amp; &lt;ok&gt;\n";
    let parsed = parse_anki_tsv(tsv, None).expect("parses");
    assert_eq!(parsed.cards.len(), 1);
    assert_eq!(parsed.cards[0].front, "What is  $x < 5$?");
    assert_eq!(parsed.cards[0].back, "Line 1\nLine 2 & <ok>");
}

#[test]
fn guards_formula_prefixes_on_export() {
    let exported = format_anki_tsv(
        &[ExportableFsrsCard {
            card_kind: FsrsCardKind::Qa,
            front: "=HYPERLINK(\"http://evil\",\"click\")",
            back: "+CMD|' /C calc'!A0",
            cloze_index: 1,
            tags: &[],
        }],
        TsvBom::WithoutBom,
    );
    assert!(!exported.starts_with(UTF8_BOM));
    assert!(exported.contains("\t'=HYPERLINK("), "{exported}");
    assert!(exported.contains("\t'+CMD|"), "{exported}");
}

#[test]
fn enforces_byte_row_column_and_separator_bounds() {
    let too_big = "a\tb\n".repeat(ANKI_TSV_MAX_BYTES / 4 + 2);
    assert!(matches!(
        parse_anki_tsv(&too_big, None),
        Err(AnkiTsvError::TooLarge { .. })
    ));

    let too_many_rows = "q\ta\n".repeat(ANKI_TSV_MAX_ROWS + 1);
    assert!(matches!(
        parse_anki_tsv(&too_many_rows, None),
        Err(AnkiTsvError::TooManyRows { .. })
    ));

    let too_many_cols = "1\t2\t3\t4\t5\t6\t7\n";
    assert!(matches!(
        parse_anki_tsv(too_many_cols, None),
        Err(AnkiTsvError::TooManyColumns { .. })
    ));

    let bad_sep = "#separator:comma\na,b\n";
    assert!(matches!(
        parse_anki_tsv(bad_sep, None),
        Err(AnkiTsvError::UnsupportedSeparator)
    ));

    assert!(matches!(
        parse_anki_tsv("a\0b\tc\n", None),
        Err(AnkiTsvError::DisallowedControlChars)
    ));
}

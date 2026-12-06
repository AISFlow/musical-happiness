//! What honest PDFs give: pages numbered from 1, text in NFC, two columns in order, and
//! the limits that cut text.

use std::num::{NonZeroU32, NonZeroU64};
use std::path::PathBuf;

use fvoci_pdf_text::{ChildCommand, ExtractError, Extractor, Limits, Truncation};

use crate::fixtures::{document, korean_line, line};
use crate::{extract, extract_within, texts};

/// A document of three pages, each with a line of its own.
fn three_pages() -> Vec<u8> {
    let pages: Vec<Vec<u8>> = ["first page", "second page", "third page"]
        .iter()
        .map(|text| line(72, 700, text).into_bytes())
        .collect();
    document(&pages).build()
}

#[tokio::test]
async fn pages_come_back_numbered_from_one_with_their_text() {
    let extraction = extract(&three_pages()).await.expect("a plain document");
    assert_eq!(
        texts(&extraction),
        [(1, "first page"), (2, "second page"), (3, "third page")]
    );
    assert_eq!(extraction.truncated(), None);
    assert_eq!(extraction.unreadable(), []);
}

#[tokio::test]
async fn korean_through_a_to_unicode_map_comes_back_in_nfc() {
    // 한글, a space, then 한국 whose map gives jamo (NFD).
    let content = korean_line(72, 700, &[1, 2, 5, 3, 4]);
    let extraction = extract(&document(&[content.into_bytes()]).build())
        .await
        .expect("a Korean page");
    assert_eq!(texts(&extraction), [(1, "한글 한국")]);
}

#[tokio::test]
async fn a_soft_hyphen_between_a_letter_and_its_accent_leaves_them_composed() {
    // The child leaves the soft hyphen out; done after NFC, that left `e` and U+0301
    // apart, not in NFC, and the parent refused the whole answer, page 1 with it.
    let pdf = document(&[
        line(72, 700, "first page").into_bytes(),
        korean_line(72, 600, &[6, 7, 8]).into_bytes(),
    ])
    .build();
    let extraction = extract(&pdf).await.expect("both pages");
    assert_eq!(texts(&extraction), [(1, "first page"), (2, "\u{00E9}")]);
}

#[tokio::test]
async fn two_columns_are_read_one_after_the_other() {
    let mut content = String::new();
    for (row, y) in (0..6).zip((600..=700).rev().step_by(20)) {
        content.push_str(&line(72, y, &format!("left column line {row}")));
        content.push_str(&line(330, y, &format!("right column line {row}")));
    }
    let extraction = extract(&document(&[content.into_bytes()]).build())
        .await
        .expect("a two-column page");
    let text = extraction.pages()[0].text();
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {text:?}"))
    };
    assert!(
        at("left column line 5") < at("right column line 0"),
        "{text:?}"
    );
    assert!(
        at("left column line 0") < at("left column line 5"),
        "{text:?}"
    );
    assert!(
        at("right column line 0") < at("right column line 5"),
        "{text:?}"
    );
}

#[tokio::test]
async fn pages_without_text_are_no_text_layer() {
    let figure = b"0.5 g 72 72 468 648 re f\n".to_vec();
    let error = extract(&document(&[figure.clone(), figure]).build())
        .await
        .expect_err("pages of figures alone");
    assert!(matches!(error, ExtractError::NoTextLayer), "{error:?}");
    assert_eq!(error.code(), "no_text_layer");
}

#[tokio::test]
async fn a_spent_budget_of_text_stops_before_the_next_page() {
    // The first page spends the budget to its last byte. The page after it, a figure,
    // has no text to cut, so only the check before reading it says the text stopped.
    let figure = b"0.5 g 72 72 468 648 re f\n".to_vec();
    let pdf = document(&[line(72, 700, "first page").into_bytes(), figure]).build();
    let spent = Limits {
        total_text_bytes: NonZeroU64::new(10).expect("10"),
        ..Limits::default()
    };
    let extraction = extract_within(&spent, &pdf).await.expect("the first page");
    assert_eq!(texts(&extraction), [(1, "first page")]);
    assert_eq!(extraction.truncated(), Some(Truncation::TotalText));
}

#[tokio::test]
async fn a_limit_that_stops_before_any_text_says_so() {
    // The first page is a figure; a limit of one page stops before the text on the
    // second. That is a truncation, not a document without text.
    let figure = b"0.5 g 72 72 468 648 re f\n".to_vec();
    let pdf = document(&[figure, line(72, 700, "after the figure").into_bytes()]).build();
    let one_page = Limits {
        pages: NonZeroU32::new(1).expect("1"),
        ..Limits::default()
    };
    let extraction = extract_within(&one_page, &pdf).await.expect("a truncation");
    assert_eq!(texts(&extraction), [(1, "")]);
    assert_eq!(extraction.truncated(), Some(Truncation::Pages));
}

#[tokio::test]
async fn the_limits_of_pages_and_of_text_cut_what_comes_back() {
    let pdf = three_pages();
    let two_pages = Limits {
        pages: NonZeroU32::new(2).expect("2"),
        ..Limits::default()
    };
    let extraction = extract_within(&two_pages, &pdf).await.expect("two pages");
    assert_eq!(texts(&extraction), [(1, "first page"), (2, "second page")]);
    assert_eq!(extraction.truncated(), Some(Truncation::Pages));

    let short_pages = Limits {
        page_text_bytes: NonZeroU32::new(6).expect("6"),
        ..Limits::default()
    };
    let extraction = extract_within(&short_pages, &pdf)
        .await
        .expect("short pages");
    assert_eq!(
        texts(&extraction),
        [(1, "first"), (2, "second"), (3, "third")]
    );
    assert_eq!(extraction.truncated(), Some(Truncation::PageText));

    let short_document = Limits {
        total_text_bytes: NonZeroU64::new(14).expect("14"),
        ..Limits::default()
    };
    let extraction = extract_within(&short_document, &pdf)
        .await
        .expect("short document");
    assert_eq!(texts(&extraction), [(1, "first page"), (2, "seco")]);
    assert_eq!(extraction.truncated(), Some(Truncation::TotalText));
}

#[tokio::test]
async fn a_pdf_over_the_input_limit_starts_no_child() {
    let pdf = three_pages();
    let small = Limits {
        input_bytes: NonZeroU64::new(100).expect("100"),
        ..Limits::default()
    };
    // A child that cannot be started would say so: the limit answers before.
    let nowhere = ChildCommand::of_executable(PathBuf::from("/nonexistent/fvoci-pdf-text"));
    let error = Extractor::new(nowhere.clone(), small)
        .extract(pdf.clone())
        .await
        .expect_err("over the limit");
    assert!(
        matches!(error, ExtractError::TooLarge { bytes, .. } if Ok(bytes) == u64::try_from(pdf.len())),
        "{error:?}"
    );
    let error = Extractor::new(nowhere, Limits::default())
        .extract(pdf)
        .await
        .expect_err("no child");
    assert!(matches!(error, ExtractError::Unavailable(_)), "{error:?}");
}

#[tokio::test]
async fn bytes_that_are_no_pdf_are_malformed() {
    let error = extract(b"%PDF-1.7\nthis is no pdf at all")
        .await
        .expect_err("no PDF");
    assert!(matches!(error, ExtractError::Malformed(_)), "{error:?}");
    let error = extract(b"").await.expect_err("nothing");
    assert!(matches!(error, ExtractError::Malformed(_)), "{error:?}");
}

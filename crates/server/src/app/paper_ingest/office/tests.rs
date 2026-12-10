use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::paper::SkipReason;

use super::{TimedOut, passages_of, within};
use crate::file_text::OfficeFormat;
use crate::file_text::fixtures::{build_simple_docx, build_simple_hwp, build_zip};

#[tokio::test]
async fn a_reading_past_its_time_is_told_to_stop_and_waited_for() {
    let ended = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&ended);
    let started = Instant::now();
    let read = within(Duration::from_millis(20), move |stop| {
        // A reader that runs until it is told to stop, or for ten seconds.
        let limit = Instant::now() + Duration::from_secs(10);
        while !stop.load(Ordering::Relaxed) && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(1));
        }
        seen.store(stop.load(Ordering::Relaxed), Ordering::Relaxed);
    })
    .await;
    assert_eq!(read.map(|done| done.is_ok()), Err(TimedOut));
    assert!(
        ended.load(Ordering::Relaxed),
        "the thread ended, told to stop, before the job gave up"
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn a_reading_within_its_time_gives_its_answer() {
    let read = within(Duration::from_secs(10), |stop| stop.load(Ordering::Relaxed)).await;
    assert!(matches!(read, Ok(Ok(false))), "{read:?}");
}

#[test]
fn a_document_of_no_text_or_that_does_not_parse_is_skipped_with_a_reason() {
    let unread = |bytes: &[u8], format| passages_of(bytes, format, Arc::default()).err();
    assert_eq!(
        unread(&build_simple_docx(&[]), OfficeFormat::Docx),
        Some(SkipReason::ScannedNoText),
        "a document of pictures"
    );
    assert_eq!(
        unread(&build_simple_hwp(&["   "]), OfficeFormat::Hwp),
        Some(SkipReason::ScannedNoText)
    );
    let readme = build_zip(&[("readme.txt", b"plain")]);
    assert_eq!(
        unread(&readme, OfficeFormat::Docx),
        Some(SkipReason::UnsupportedFormat)
    );
    assert_eq!(
        unread(b"PK\x03\x04 broken", OfficeFormat::Hwpx),
        Some(SkipReason::UnsupportedFormat)
    );
}

#[test]
fn a_cut_is_recorded_with_the_passages() {
    let whole = passages_of(
        &build_simple_docx(&["짧은 문서"]),
        OfficeFormat::Docx,
        Arc::default(),
    );
    let whole = whole.expect("passages");
    assert_eq!((whole.pages.len(), whole.truncated), (1, false));

    let paragraph = "가나다라마바사 ".repeat(1_000);
    let paragraphs: Vec<&str> = std::iter::repeat_n(paragraph.as_str(), 160).collect();
    let long = build_simple_docx(&paragraphs);
    let cut = passages_of(&long, OfficeFormat::Docx, Arc::default()).expect("passages");
    assert!(cut.truncated, "past the office text bound");
    assert!(!cut.pages.is_empty());
}

//! Hostile PDFs: each comes back as text or as a typed error, within the wall time,
//! and the test (the parent) goes on.

use std::num::{NonZeroU32, NonZeroU64};
use std::time::{Duration, Instant};

use fvoci_pdf_text::{Death, ExtractError, Extraction, Limits, Truncation};

use crate::fixtures::{Pdf, deflate_bomb, document, fonts, line, page_dictionary, stream};
use crate::{extract_within, texts};

/// The limits of the hostile tests: the defaults, which the server uses.
fn limits() -> Limits {
    Limits::default()
}

/// Reads `pdf`, and checks that the answer came within the wall time.
async fn survive(limits: &Limits, pdf: &[u8]) -> Result<Extraction, ExtractError> {
    let started = Instant::now();
    let result = extract_within(limits, pdf).await;
    let took = started.elapsed();
    assert!(
        took < limits.wall_time + Duration::from_secs(5),
        "{took:?}: {result:?}"
    );
    result
}

/// A document whose first page's content is a 2 GiB deflate bomb of spaces, and whose
/// second page is honest.
fn bomb_page() -> Vec<u8> {
    let mut pdf = document(&[Vec::new(), line(72, 700, "after the bomb").into_bytes()]);
    pdf.put(
        11,
        stream("/Filter /FlateDecode", &deflate_bomb(b' ', 2048)),
    );
    pdf.build()
}

/// A document whose first page says `text` and whose next `bombs` pages are each a
/// 2 GiB deflate bomb of spaces, which the reader inflates to its bound of 256 MiB.
/// Each costs the child some 0.2 s of CPU in the reader's first pass over every page,
/// and 0.8 s more if it is read for its text (measured on the child of the tests, in
/// the dev and the release profile alike: the reader and its inflater are optimized in
/// both).
fn bombs_after(text: &str, bombs: u32) -> Vec<u8> {
    let mut pages = vec![line(72, 700, text).into_bytes()];
    pages.extend((0..bombs).map(|_| Vec::new()));
    let mut pdf = document(&pages);
    let bomb = deflate_bomb(b' ', 2048);
    for page in 1..=bombs {
        // The content of page n is object 9 + 2n (`document`).
        pdf.put(11 + 2 * page, stream("/Filter /FlateDecode", &bomb));
    }
    pdf.build()
}

#[tokio::test]
async fn a_deflate_bomb_in_a_content_stream() {
    // The reader stops inflating a stream at 256 MiB; the page holds only spaces.
    let result = survive(&limits(), &bomb_page()).await;
    let extraction = result.expect("the reader stops inflating at its own bound");
    assert_eq!(texts(&extraction), [(1, ""), (2, "after the bomb")]);
}

#[tokio::test]
async fn deflate_bombs_under_a_short_cpu_time_end_the_child() {
    // Four bomb pages, read, take some 4 s of CPU: four times the limit. The reader's
    // first pass over them alone (some 0.85 s) may or may not leave page 1 time to
    // come back; either way the reading ends for its CPU time.
    let short = Limits {
        cpu_seconds: NonZeroU32::new(1).expect("1 s"),
        ..limits()
    };
    match survive(&short, &bombs_after("before the bombs", 4)).await {
        Err(error) => {
            assert!(
                matches!(error, ExtractError::Killed(Death::CpuTime)),
                "{error:?}"
            );
            assert_eq!(error.code(), "killed");
        }
        Ok(extraction) => {
            assert_eq!(texts(&extraction)[0], (1, "before the bombs"));
            assert_eq!(
                extraction.truncated(),
                Some(Truncation::Killed(Death::CpuTime))
            );
        }
    }
}

#[tokio::test]
async fn a_page_that_ends_the_child_leaves_the_pages_before_it() {
    // The first pass over two bomb pages (some 0.43 s of CPU) comes before page 1;
    // reading page 2 for its text costs 0.85 s more and the child dies of its CPU time
    // there (or on page 3, on a faster machine). Page 1, written before, comes back.
    let short = Limits {
        cpu_seconds: NonZeroU32::new(1).expect("1 s"),
        ..limits()
    };
    let extraction = survive(&short, &bombs_after("before the bombs", 2))
        .await
        .expect("page 1");
    let pages = texts(&extraction);
    assert_eq!(pages[0], (1, "before the bombs"));
    assert!(pages.len() < 3, "{pages:?}");
    assert_eq!(
        extraction.truncated(),
        Some(Truncation::Killed(Death::CpuTime))
    );
}

#[tokio::test]
async fn a_spent_budget_of_text_reads_no_further_page() {
    // The first page spends the text of the document to its last byte. The reader's
    // first pass over the two bomb pages after it costs some 0.4 s of CPU; reading
    // them for their text would cost 1.6 s more, past the limit, and the first page
    // would go with it. (Without the clock, `reading.rs` holds the same rule.)
    let spent = Limits {
        total_text_bytes: NonZeroU64::new(10).expect("10"),
        cpu_seconds: NonZeroU32::new(1).expect("1 s"),
        ..limits()
    };
    let extraction = survive(&spent, &bombs_after("first page", 2))
        .await
        .expect("the first page");
    assert_eq!(texts(&extraction), [(1, "first page")]);
    assert_eq!(extraction.truncated(), Some(Truncation::TotalText));
}

// macOS does not enforce the limit of the address space; the child does not set it.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_deflate_bomb_under_a_small_address_space_aborts_the_child() {
    let small = Limits {
        address_space_bytes: NonZeroU64::new(192 << 20).expect("192 MiB"),
        ..limits()
    };
    let error = survive(&small, &bomb_page())
        .await
        .expect_err("out of memory");
    assert!(
        matches!(error, ExtractError::Killed(Death::Aborted)),
        "{error:?}"
    );
}

/// A document whose page's resources hold an array nested `depth` deep.
fn nested_resources(depth: usize) -> Vec<u8> {
    let mut pdf = document(&[line(72, 700, "nested").into_bytes()]);
    let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    pdf.put(
        10,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 11 0 R \
             /Resources << /Font << /F1 3 0 R >> /Deep {nested} >> >>"
        ),
    );
    pdf.build()
}

/// A page tree `depth` levels deep with one page at its bottom.
fn deep_page_tree(depth: u32) -> Vec<u8> {
    let mut pdf = Pdf::default();
    pdf.put(1, "<< /Type /Catalog /Pages 100 0 R >>");
    fonts(&mut pdf);
    for level in 0..depth {
        let node = 100 + level;
        let parent = if level == 0 {
            String::new()
        } else {
            format!("/Parent {} 0 R", node - 1)
        };
        pdf.put(
            node,
            format!(
                "<< /Type /Pages {parent} /Kids [{} 0 R] /Count 1 >>",
                node + 1
            ),
        );
    }
    let leaf = 100 + depth;
    pdf.put(leaf, page_dictionary(leaf - 1, leaf + 1)).put(
        leaf + 1,
        stream("", line(72, 700, "at the bottom").as_bytes()),
    );
    pdf.build()
}

#[tokio::test]
async fn a_deeply_nested_object_graph() {
    // The reader parses nesting by recursion: a million arrays overflow the child's
    // stack, a thousand do not (where between lies depends on how it was optimized).
    let error = survive(&limits(), &nested_resources(1_000_000))
        .await
        .expect_err("a stack");
    assert!(
        matches!(error, ExtractError::Killed(Death::Aborted)),
        "{error:?}"
    );
    let extraction = survive(&limits(), &nested_resources(1_000))
        .await
        .expect("read");
    assert_eq!(texts(&extraction), [(1, "nested")]);
}

#[tokio::test]
async fn a_deeply_nested_page_tree() {
    let error = survive(&limits(), &deep_page_tree(100_000))
        .await
        .expect_err("a stack");
    assert!(
        matches!(error, ExtractError::Killed(Death::Aborted)),
        "{error:?}"
    );
    let extraction = survive(&limits(), &deep_page_tree(1_000))
        .await
        .expect("read");
    assert_eq!(texts(&extraction), [(1, "at the bottom")]);
}

#[tokio::test]
async fn a_cycle_of_references() {
    // The page tree lists itself among its kids, the page names the tree as its
    // parent, and the content stream's length is itself.
    let mut pdf = document(&[line(72, 700, "in a cycle").into_bytes()]);
    pdf.put(2, "<< /Type /Pages /Kids [2 0 R 10 0 R 2 0 R] /Count 3 >>")
        .put(
            10,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
             /Resources << /Font << /F1 3 0 R >> >> /Contents [11 0 R 20 0 R] >>",
        )
        .put(20, "<< /Length 20 0 R >>\nstream\nBT ET\nendstream");
    let extraction = survive(&limits(), &pdf.build()).await.expect("the page");
    // The tree counts three kids; the two that are the tree itself are no pages.
    assert_eq!(texts(&extraction), [(1, "in a cycle"), (2, ""), (3, "")]);
    let unreadable: Vec<u32> = extraction.unreadable().iter().map(|n| n.get()).collect();
    assert_eq!(unreadable, [2, 3]);
}

#[tokio::test]
async fn a_truncated_file() {
    let pages: Vec<Vec<u8>> = (1..=3)
        .map(|n| line(72, 700, &format!("page {n} of three")).into_bytes())
        .collect();
    let whole = document(&pages).build();
    // Without its cross-reference table the reader finds the objects by scanning:
    // three quarters of the file still hold two pages' text.
    let extraction = survive(&limits(), &whole[..whole.len() * 3 / 4])
        .await
        .expect("read");
    assert_eq!(
        texts(&extraction),
        [(1, "page 1 of three"), (2, "page 2 of three"), (3, "")]
    );
    // Half of it holds the page tree and no page's content: three pages, unreadable.
    let extraction = survive(&limits(), &whole[..whole.len() / 2])
        .await
        .expect("half");
    let unreadable: Vec<u32> = extraction.unreadable().iter().map(|n| n.get()).collect();
    assert_eq!(unreadable, [1, 2, 3]);
    assert_eq!(texts(&extraction), [(1, ""), (2, ""), (3, "")]);
    for keep in [40, 9] {
        let error = survive(&limits(), &whole[..keep])
            .await
            .expect_err("a header");
        assert!(
            matches!(error, ExtractError::Malformed(_)),
            "{keep}: {error:?}"
        );
    }
}

#[tokio::test]
async fn a_huge_declared_page_count() {
    let mut pdf = document(&[line(72, 700, "the only page").into_bytes()]);
    pdf.put(2, "<< /Type /Pages /Kids [10 0 R] /Count 2147483647 >>");
    let extraction = survive(&limits(), &pdf.build()).await.expect("one page");
    // The reader counts the leaves of the tree, not what the tree declares.
    assert_eq!(texts(&extraction), [(1, "the only page")]);
}

#[tokio::test]
async fn an_encrypted_pdf() {
    let mut pdf = document(&[line(72, 700, "secret").into_bytes()]);
    let owner = "4F".repeat(32);
    let user = "55".repeat(32);
    pdf.put(
        30,
        format!("<< /Filter /Standard /V 1 /R 2 /O <{owner}> /U <{user}> /P -44 >>"),
    )
    .trailer(&format!(
        "/Encrypt 30 0 R /ID [<{0}> <{0}>]",
        "AB".repeat(16)
    ));
    let error = survive(&limits(), &pdf.build())
        .await
        .expect_err("a password");
    assert!(matches!(error, ExtractError::Encrypted), "{error:?}");
    assert_eq!(error.code(), "encrypted");
}

#[tokio::test]
async fn a_font_that_inflates() {
    // The Korean font embeds a program that is a 2 GiB deflate bomb, and so is its
    // /ToUnicode map; the page's text in Helvetica is read all the same.
    let content = format!(
        "{}{}",
        line(72, 700, "beside the font"),
        crate::fixtures::korean_line(72, 680, &[1, 2])
    );
    let mut pdf = document(&[content.into_bytes()]);
    pdf.put(
        7,
        "<< /Type /FontDescriptor /FontName /KoreanSans /Flags 4 \
         /FontBBox [0 -200 1000 800] /ItalicAngle 0 /Ascent 800 /Descent -200 \
         /CapHeight 700 /StemV 80 /FontFile2 8 0 R >>",
    )
    .put(8, stream("/Filter /FlateDecode", &deflate_bomb(0, 2048)))
    .put(6, stream("/Filter /FlateDecode", &deflate_bomb(b'%', 2048)));
    let extraction = survive(&limits(), &pdf.build())
        .await
        .expect("the Helvetica line");
    assert_eq!(texts(&extraction), [(1, "beside the font")]);
}

//! API integration tests for lossless Anki `.tsv` round-trips, HTML/XSS sanitization,
//! and strict `clozeIndex` validation across create, patch, and TSV import.

use fvoci_model::fsrs::{AnkiImportResult, FsrsCardView, UTF8_BOM};
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WS};

const LOSSLESS_CASES: [(&str, &str); 21] = [
    ("LaTeX nabla", "$\\nabla f = 0$"),
    ("LaTeX neq/nu", "$a \\neq b$ and $\\nu$ and $\\text{ok}$"),
    ("Windows path", "C:\\new\\notes\\test\\tab.txt"),
    ("Trailing backslash", "trailing\\"),
    ("Double backslash", "\\\\double\\\\slash"),
    ("Multiline", "Line 1\nLine 2\nLine 3"),
    ("Embedded tabs", "col1\tcol2\tcol3"),
    (
        "Mixed quote/tab/nl",
        "He said \"hi\"\tcol2\nline2 \"quoted\"",
    ),
    ("Literal outer quotes", "\"already quoted\""),
    ("Formula =", "=SUM(A1)"),
    ("Formula +", "+CMD|' /C calc'!A0"),
    ("Formula -", "-2+3"),
    ("Plain negative number", "-42.5"),
    ("Formula @", "@mention"),
    (
        "Formula with quotes",
        "=HYPERLINK(\"http://evil\",\"click\")",
    ),
    ("Fullwidth formula =", "＝1+1"),
    ("Apostrophe +", "'+"),
    ("Apostrophe =", "'="),
    ("Apostrophe @", "'@"),
    ("Double apostrophe =", "''=x"),
    ("Normal apostrophe text", "'quoted'"),
];

fn assert_golden_anki_export(body: &str) {
    assert!(body.starts_with(UTF8_BOM), "BOM prefix present");
    assert!(body.contains("#fvoci-format:v1\n"), "{body}");
    assert!(!body.contains("#fvoci-escape:v1"), "{body}");
    assert!(
        body.contains("Basic\tLaTeX nabla\t$\\nabla f = 0$\t1\trt\n"),
        "single backslashes preserved for Anki: {body}"
    );
    assert!(
        body.contains("Basic\tWindows path\tC:\\new\\notes\\test\\tab.txt\t1\trt\n"),
        "Windows path single backslashes preserved for Anki: {body}"
    );
    assert!(body.contains("\t'=SUM(A1)\t"), "formula guarded: {body}");
    assert!(body.contains("\t'@mention\t"), "mention guarded: {body}");
    assert!(body.contains("\t''+\t"), "apostrophe + guarded: {body}");
    assert!(
        body.contains("\t'''=x\t"),
        "double apostrophe guarded: {body}"
    );
    assert!(
        body.contains("\t'quoted'\t"),
        "normal apostrophe unchanged: {body}"
    );
}

#[tokio::test]
async fn fsrs_anki_tsv_round_trip_xss_and_content_disposition() {
    let th = Setup::native().start().await.init_basic().await;

    let raw_html_tsv = concat!(
        "#separator:tab\n",
        "#html:true\n",
        "<b>Gauss</b> <script>alert(1)</script> \\(\\nabla \\cdot E = \\rho\\) $x < 5$\t$a \\neq b$ and $\\nu$<br>Line 2\tmath calculus\n",
        "Cloze {{c1::ATP}} <img src=x onerror=alert(2)>\tEnergy currency\tbio\n",
    );
    let imported_html: AnkiImportResult = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": raw_html_tsv}),
        )
        .await
        .created_json();
    assert_eq!(imported_html.imported_count, 2);
    assert_eq!(imported_html.skipped_count, 0);
    assert_eq!(
        imported_html.cards[0].card.front,
        "Gauss  \\(\\nabla \\cdot E = \\rho\\) $x < 5$"
    );
    assert_eq!(
        imported_html.cards[0].card.back,
        "$a \\neq b$ and $\\nu$\nLine 2"
    );
    assert_eq!(imported_html.cards[1].card.front, "Cloze {{c1::ATP}}");

    for (front, back) in LOSSLESS_CASES {
        let _: FsrsCardView = th
            .client
            .post(
                &format!("{TEST_WS}/learning/fsrs/cards"),
                &json!({"cardKind": "qa", "front": front, "back": back, "tags": ["rt"]}),
            )
            .await
            .created_json();
    }

    let exported = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/export/tsv?bom=true"))
        .await;
    exported.check_status(StatusCode::OK);
    let disposition = exported.header("content-disposition");
    assert!(
        disposition.contains("attachment; filename="),
        "{disposition}"
    );
    assert!(disposition.contains("filename*=UTF-8''"), "{disposition}");
    assert_golden_anki_export(&exported.text());

    let no_bom = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/export/tsv?bom=false"))
        .await;
    no_bom.check_status(StatusCode::OK);
    let no_bom_text = no_bom.text();
    assert!(!no_bom_text.starts_with(UTF8_BOM));

    let reimported: AnkiImportResult = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": no_bom_text}),
        )
        .await
        .created_json();
    assert_eq!(reimported.imported_count, 2 + LOSSLESS_CASES.len());
    assert_eq!(reimported.skipped_count, 0);
    assert_eq!(
        reimported.cards[0].card.front,
        "Gauss  \\(\\nabla \\cdot E = \\rho\\) $x < 5$"
    );
    assert_eq!(
        reimported.cards[0].card.back,
        "$a \\neq b$ and $\\nu$\nLine 2"
    );
    for (offset, (want_front, want_back)) in LOSSLESS_CASES.iter().enumerate() {
        let card = &reimported.cards[offset + 2].card;
        assert_eq!(card.front, *want_front, "case {offset}");
        assert_eq!(card.back, *want_back, "case {offset}");
    }

    th.teardown().await;
}

#[tokio::test]
async fn fsrs_rejects_cloze_index_missing_from_deletions_on_create_patch_and_import() {
    let th = Setup::native().start().await.init_basic().await;

    // Create with clozeIndex = 3 when only {{c1::ATP}} exists -> 400.
    th.client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "Cells make {{c1::ATP}}.",
                "clozeIndex": 3,
            }),
        )
        .await
        .check_bad_request();

    // Create valid c1 card, then patch clozeIndex -> 3 -> 400.
    let c1_card: FsrsCardView = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "Cells make {{c1::ATP}}.",
                "clozeIndex": 1,
            }),
        )
        .await
        .created_json();
    th.client
        .patch(
            &format!("{TEST_WS}/learning/fsrs/cards/{}", c1_card.card.id),
            &json!({"clozeIndex": 3}),
        )
        .await
        .check_bad_request();

    // Create c1+c2 card at clozeIndex 2, then patch front to drop c2 without changing index -> 400.
    let c2_card: FsrsCardView = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "Cells make {{c1::ATP}} in {{c2::mitochondria}}.",
                "clozeIndex": 2,
            }),
        )
        .await
        .created_json();
    th.client
        .patch(
            &format!("{TEST_WS}/learning/fsrs/cards/{}", c2_card.card.id),
            &json!({"front": "Cells make {{c1::ATP}}."}),
        )
        .await
        .check_bad_request();

    // TSV import with Cells make {{c1::ATP}}. and explicit clozeIndex 3 is rejected cleanly.
    let bad_tsv = concat!(
        "#separator:tab\n",
        "#html:false\n",
        "#notetype column:1\n",
        "#tags column:5\n",
        "Cloze\tCells make {{c1::ATP}}.\tExtra\t3\tbio\n",
    );
    let imported: AnkiImportResult = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": bad_tsv}),
        )
        .await
        .created_json();
    assert_eq!(imported.imported_count, 0);
    assert_eq!(imported.skipped_count, 1);
    assert!(
        imported
            .warnings
            .iter()
            .any(|warning| warning.contains("clozeIndex 3")),
        "{:?}",
        imported.warnings
    );

    th.teardown().await;
}

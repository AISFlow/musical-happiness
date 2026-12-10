//! Positive parity for page appearances (`icon`, gradient presets, refcounted cover blob
//! upload/download/delete) and SSRF-safe `/북마크` unfurl (`unfurlBookmark`).

use reqwest::multipart::{Form, Part};
use serde_json::json;

use super::Case;

const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xae,
    0x42, 0x60, 0x82,
];

pub(super) async fn exercise(case: &mut Case, site: &str) {
    let label = case.label.clone();
    let board = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("{label} layout"), "visibility": "private"}),
        )
        .await
        .value();
    let board_id = case.remember(&board, "id");
    let target = &[("targetKind", "container"), ("targetId", board_id.as_str())];
    case.run("getAppearance", target, json!({})).await;
    case.run(
        "putAppearance",
        target,
        json!({"icon": "🗂️", "coverPreset": "ocean", "coverPosition": 35}),
    )
    .await;
    let upload = case
        .request("uploadAppearanceCover", target)
        .multipart(Form::new().part(
            "file",
            Part::bytes(TINY_PNG.to_vec()).file_name("cover.png"),
        ));
    case.send("uploadAppearanceCover", upload).await;
    let cover = case.run("getAppearanceCover", target, json!({})).await;
    assert_eq!(cover.body, TINY_PNG, "cover body matches uploaded PNG");
    case.run("deleteAppearance", target, json!({})).await;
    let unfurled = case
        .run(
            "unfurlBookmark",
            &[],
            json!({
                "url": format!("{site}/article/{label}-kept"),
                "containerId": board_id,
            }),
        )
        .await
        .value();
    assert_eq!(
        unfurled["siteName"], "Fake Web",
        "unfurled bookmark siteName"
    );
}

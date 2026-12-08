//! Positive parity for the reader: pages clipped from a site on a loopback port, its
//! feed, the items' marks, and a highlight that makes its author an FSRS card.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case, site: &str) {
    let label = case.label.clone();
    let clipped = case
        .run(
            "clipReaderUrl",
            &[],
            json!({"url": format!("{site}/article/{label}-kept"), "tags": ["parity"]}),
        )
        .await
        .value();
    let item = case.remember(&clipped["item"], "id");
    let spare = case
        .run(
            "clipReaderUrl",
            &[],
            json!({"url": format!("{site}/article/{label}-spare")}),
        )
        .await
        .value();
    let spare = case.remember(&spare["item"], "id");
    let feed = case
        .run(
            "createReaderFeed",
            &[],
            json!({"url": format!("{site}/feed.xml"), "folder": "Parity"}),
        )
        .await
        .value();
    let feed = case.remember(&feed, "id");
    let at_feed = &[("readerFeedId", feed.as_str())];
    case.present("listReaderFeeds", &[], &feed).await;
    case.run(
        "patchReaderFeed",
        at_feed,
        json!({"title": format!("{label} feed")}),
    )
    .await;
    case.run("refreshReaderFeed", at_feed, json!({})).await;
    case.run("refreshReaderFeeds", &[], json!({})).await;
    case.present("listReaderItems", &[], &item).await;
    let at_item = &[("readerItemId", item.as_str())];
    case.present("getReaderItem", at_item, &item).await;
    case.run(
        "patchReaderItem",
        at_item,
        json!({"isStarred": true, "tags": ["parity", "kept"]}),
    )
    .await;
    let highlight = case
        .run(
            "createReaderHighlight",
            at_item,
            json!({"quoteText": "A calm paragraph", "note": "Why calm?", "startOffset": 0, "endOffset": 16}),
        )
        .await
        .value();
    let highlight = case.remember(&highlight, "id");
    let at_highlight = &[
        ("readerItemId", item.as_str()),
        ("highlightId", highlight.as_str()),
    ];
    case.run(
        "patchReaderHighlight",
        at_highlight,
        json!({"color": "blue"}),
    )
    .await;
    case.run(
        "createReaderHighlightCard",
        at_highlight,
        json!({"cardKind": "qa"}),
    )
    .await;
    case.run("deleteReaderHighlight", at_highlight, json!({}))
        .await;
    case.run(
        "deleteReaderItem",
        &[("readerItemId", spare.as_str())],
        json!({}),
    )
    .await;
    case.run("deleteReaderFeed", at_feed, json!({})).await;
}

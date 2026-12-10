//! Positive parity for the reader: pages clipped from a site on a loopback port, its
//! feed, the items' marks, and a highlight that makes its author an FSRS card; then a
//! feed and a bookmark imported without a fetch, and the bookmark's page read later.

use reqwest::multipart::{Form, Part};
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
    exercise_imports(case, site).await;
}

/// A feed of an OPML file and a bookmark of a CSV, kept unread; the bookmark's page read.
async fn exercise_imports(case: &mut Case, site: &str) {
    let label = case.label.clone();
    let opml = format!(
        "<opml><body><outline text=\"Parity\"><outline xmlUrl=\"{site}/feed-{label}.xml\"/>\
         </outline></body></opml>"
    );
    let form = Form::new().part("file", Part::bytes(opml.into_bytes()).file_name("p.opml"));
    let request = case.request("importReaderOpml", &[]).multipart(form);
    let imported = case.send("importReaderOpml", request).await.value();
    assert_eq!(imported["added"], 1, "{imported}");
    let csv = format!("title,url\n{label} bookmark,{site}/article/{label}-bookmark\n");
    let form = Form::new().part("file", Part::bytes(csv.into_bytes()).file_name("p.csv"));
    let request = case.request("importReaderBookmarks", &[]).multipart(form);
    let imported = case.send("importReaderBookmarks", request).await.value();
    assert_eq!(imported["added"], 1, "{imported}");
    let listed = case.run("listReaderItems", &[], json!({})).await.value();
    let bookmark = listed["items"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|item| {
                item["url"]
                    .as_str()
                    .is_some_and(|url| url.ends_with("-bookmark"))
            })
        })
        .cloned()
        .unwrap_or_else(|| panic!("the bookmark is listed: {listed}"));
    let bookmark = case.remember(&bookmark, "id");
    let read = case
        .run("snapshotReaderItems", &[], json!({"itemIds": [bookmark]}))
        .await
        .value();
    let read_items = read["items"].as_array().expect("the items");
    assert_eq!(read_items.len(), 1, "{read}");
    assert!(
        read_items[0]["canonicalUrl"]
            .as_str()
            .is_some_and(|url| !url.is_empty()),
        "its page was read: {read}"
    );
}

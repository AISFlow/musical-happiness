//! Positive parity for anchored inline text-range comment threads and messages.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let wiki_id = case
        .make(
            "createWiki",
            &[],
            json!({"title": format!("{} inline wiki", case.label), "visibility": "private"}),
        )
        .await;
    let page_id = case
        .make(
            "createPage",
            &[("wikiId", wiki_id.as_str())],
            json!({"title": format!("{} inline page", case.label)}),
        )
        .await;
    let at_block = &[("blockId", page_id.as_str())];

    let thread_id = case
        .make(
            "createInlineCommentThread",
            at_block,
            json!({
                "anchorQuote": format!("{} anchor", case.label),
                "body": format!("{} first inline comment", case.label),
            }),
        )
        .await;
    let at_thread = &[
        ("blockId", page_id.as_str()),
        ("threadId", thread_id.as_str()),
    ];

    case.present("listInlineCommentThreads", at_block, &thread_id)
        .await;

    let message_id = case
        .make(
            "createInlineCommentMessage",
            at_thread,
            json!({"body": format!("{} reply", case.label)}),
        )
        .await;
    let at_message = &[
        ("blockId", page_id.as_str()),
        ("threadId", thread_id.as_str()),
        ("messageId", message_id.as_str()),
    ];

    case.run(
        "patchInlineCommentMessage",
        at_message,
        json!({"body": format!("{} edited reply", case.label)}),
    )
    .await;
    case.run("resolveInlineCommentThread", at_thread, json!({}))
        .await;
    case.run("reopenInlineCommentThread", at_thread, json!({}))
        .await;
    case.run("deleteInlineCommentMessage", at_message, json!({}))
        .await;
}

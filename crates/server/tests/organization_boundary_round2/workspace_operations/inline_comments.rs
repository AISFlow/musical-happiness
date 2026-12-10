//! Positive parity for anchored inline text-range comment threads and messages.

use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let wiki = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("{} inline wiki", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki_id = case.remember(&wiki, "id");
    let page = case
        .run(
            "createPage",
            &[("wikiId", wiki_id.as_str())],
            json!({"title": format!("{} inline page", case.label)}),
        )
        .await
        .value();
    let page_id = case.remember(&page, "id");
    let at_block = &[("blockId", page_id.as_str())];

    let created = case
        .run(
            "createInlineCommentThread",
            at_block,
            json!({
                "anchorQuote": format!("{} anchor", case.label),
                "body": format!("{} first inline comment", case.label),
            }),
        )
        .await
        .value();
    let thread_id = case.remember(&created, "id");
    let at_thread = &[
        ("blockId", page_id.as_str()),
        ("threadId", thread_id.as_str()),
    ];

    case.present("listInlineCommentThreads", at_block, &thread_id)
        .await;

    let reply = case
        .run(
            "createInlineCommentMessage",
            at_thread,
            json!({"body": format!("{} reply", case.label)}),
        )
        .await
        .value();
    let message_id = case.remember(&reply, "id");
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

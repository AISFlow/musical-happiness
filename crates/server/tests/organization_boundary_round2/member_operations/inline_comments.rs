//! The member's inline thread on the card, for the boundary sweep.

use serde_json::{Value, json};

use super::super::common::Client;
use super::text;

/// A thread the member starts on `card`, and its first message.
pub(super) async fn member_thread(member: &Client, at: &str, card: &str) -> [String; 2] {
    let thread = member
        .post(
            &format!("{at}/blocks/{card}/inline-threads"),
            &json!({"anchorQuote": "member quote", "body": "member inline comment"}),
        )
        .await
        .value();
    [text(&thread, "id"), text(&thread["messages"][0], "id")]
}

/// `path` with the thread and its message in their places.
pub(super) fn fill(path: &str, thread: &[String; 2]) -> String {
    path.replace("{threadId}", &thread[0])
        .replace("{messageId}", &thread[1])
}

/// The body an inline thread operation takes, if `operation` is one.
pub(super) fn body(operation: &str) -> Option<Value> {
    match operation {
        "createInlineCommentThread" => {
            Some(json!({ "anchorQuote": "card quote", "body": "inline note" }))
        }
        "createInlineCommentMessage" | "patchInlineCommentMessage" => {
            Some(json!({ "body": "inline reply" }))
        }
        _ => None,
    }
}

//! The inline comment threads of [`super`]'s blocks: one is started on the block for an
//! operation whose path names a thread or a message of it.

use serde_json::{Value, json};

use crate::common::UNKNOWN_ID;

use super::{Things, World};

/// The operations whose paths name a thread of a block (and a message of it).
const ON_A_THREAD: [&str; 5] = [
    "createInlineCommentMessage",
    "patchInlineCommentMessage",
    "deleteInlineCommentMessage",
    "resolveInlineCommentThread",
    "reopenInlineCommentThread",
];

/// The threads of the block of `things`, as the API names them.
fn threads_of(things: &Things) -> String {
    format!(
        "/w/{}/blocks/{}/inline-threads",
        things.workspace, things.block
    )
}

impl World {
    /// Starts a thread on the block of `things` for an operation that names one. A block
    /// that takes none (a trip has none, a diary's entry takes none) is left without:
    /// what the operation answers then is what the test asks.
    pub(super) async fn start_a_thread(&self, operation: &str, things: &Things) {
        if ON_A_THREAD.contains(&operation) {
            let started = self
                .ts
                .client
                .post(&threads_of(things), &new_thread())
                .await;
            drop(started);
        }
    }

    /// `path` with `{threadId}` and `{messageId}` filled in by the first thread of the
    /// block of `things` and its first message, or by identifiers of nothing where the
    /// block has none.
    pub(super) async fn with_a_thread(&self, path: String, things: &Things) -> String {
        if !path.contains("{threadId}") {
            return path;
        }
        let listed = self.ts.client.get(&threads_of(things)).await;
        let first = listed
            .status
            .is_success()
            .then(|| listed.value())
            .and_then(|threads| threads.get(0).cloned());
        let id_of = |value: Option<&Value>| {
            value
                .and_then(|value| value["id"].as_str())
                .unwrap_or(UNKNOWN_ID)
                .to_owned()
        };
        let thread = id_of(first.as_ref());
        let message = id_of(first.as_ref().and_then(|thread| thread["messages"].get(0)));
        path.replace("{threadId}", &thread)
            .replace("{messageId}", &message)
    }
}

/// A thread's first message, over the text the fixtures write.
fn new_thread() -> Value {
    json!({"anchorQuote": "said", "body": "a note"})
}

/// The body an inline comment operation is sent with; `None` for another operation.
pub(super) fn body(operation: &str) -> Option<Value> {
    match operation {
        "createInlineCommentThread" => Some(new_thread()),
        "createInlineCommentMessage" | "patchInlineCommentMessage" => {
            Some(json!({"body": "a reply"}))
        }
        _ => None,
    }
}

//! The links the founder shares and the containers the plain member joins, for the
//! boundary sweep.

use serde_json::json;

use super::super::common::Client;
use super::text;

/// Shares `container` under workspace path `at` and returns its read token.
async fn share_token(founder: &Client, at: &str, container: &str) -> String {
    let sharing = founder
        .post(
            &format!("{at}/containers/{container}/public-link"),
            &json!({"enabled": true}),
        )
        .await
        .value();
    text(&sharing, "token")
}

/// Shares each of `ids` and has `member` join it, so that the member asks what members
/// are asked; returns the read tokens of the links, in the order of `ids`.
pub(super) async fn share_and_join(
    founder: &Client,
    member: &Client,
    at: &str,
    ids: [&str; 5],
) -> [String; 5] {
    let mut tokens = Vec::with_capacity(ids.len());
    for id in ids {
        tokens.push(share_token(founder, at, id).await);
        member
            .post(&format!("{at}/containers/{id}/join"), &json!({}))
            .await
            .check_ok();
    }
    tokens
        .try_into()
        .expect("one read token for each of the five containers")
}

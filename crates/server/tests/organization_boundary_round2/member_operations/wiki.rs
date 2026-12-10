//! The wiki the founder writes for the boundary sweep: a page with two versions, a
//! comment on it, and a synced block the wiki owns.

use serde_json::json;

use super::super::common::Client;
use super::text;

/// A wiki of the workspace at `at` for everybody in it, with a page, a comment on it and
/// a synced block the wiki owns: the identifiers of the four.
pub(super) async fn wiki_with_a_page(
    founder: &Client,
    at: &str,
    name: &str,
) -> (String, String, String, String) {
    let wiki = founder
        .post(
            &format!("{at}/wikis"),
            &json!({"title": format!("{name} wiki"), "visibility": "open"}),
        )
        .await
        .value();
    let wiki = text(&wiki, "id");
    let page = founder
        .post(
            &format!("{at}/wikis/{wiki}/pages"),
            &json!({"title": format!("{name} page")}),
        )
        .await
        .value();
    let said = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} comment")}]}]});
    // Two bodies written to the page are two versions of it: the member reads the first
    // and goes back to it, which writes it to the page again.
    let at_page = format!("{at}/wikis/{wiki}/pages/{}", text(&page, "id"));
    let mut read_at = page["updatedAt"].clone();
    let again = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("{name} body again")}]}]});
    for body in [said.clone(), again] {
        let written = founder
            .patch(&at_page, &json!({"readAt": read_at, "body": body}))
            .await;
        written.check_ok();
        read_at = written.value()["updatedAt"].clone();
    }
    let page = text(&page, "id");
    let comment = founder
        .post(
            &format!("{at}/wikis/{wiki}/pages/{page}/comments"),
            &json!({ "body": said }),
        )
        .await
        .value();
    let synced = founder
        .post(
            &format!("{at}/synced-blocks"),
            &json!({"sourceContainerId": wiki, "title": name, "bodyJson": said}),
        )
        .await
        .value();
    (wiki, page, text(&comment, "id"), text(&synced, "id"))
}

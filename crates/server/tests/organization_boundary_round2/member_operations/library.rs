//! Library item, personal DAV file, and card citation fixtures seeded for the plain-member sweep.

use reqwest::Method;
use serde_json::{Value, json};

use crate::common::{Client, TestServer};

/// Library fixture identifiers seeded per organization for the plain-member sweep.
pub(super) struct LibraryFixtures {
    pub(super) item_key: String,
    pub(super) dav_node_id: String,
    pub(super) card_citation: String,
    pub(super) block_citation: String,
}

fn text(value: &Value, field: &str) -> String {
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("{field} in {value}"))
        .to_owned()
}

pub(super) async fn seed(
    server: &TestServer,
    founder: &Client,
    member: &Client,
    (org_id, at, board, card_id, name): (&str, &str, &str, &str, &str),
) -> LibraryFixtures {
    let bib = format!(
        "@article{{sweep2026,\n  title = {{{name} Paper RAG Study}},\n  author = {{Kim, Minsoo}},\n  year = {{2026}},\n  doi = {{10.1000/sweep-25b}}\n}}\n"
    );
    let imported = Client::send(
        member
            .request(Method::POST, &format!("{at}/library/import/bibliography"))
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(bib),
    )
    .await
    .value();
    let item_key = text(&imported["items"][0], "itemKey");
    member
        .post(
            &format!("{at}/library/visibility"),
            &json!({
                "items": [{"libraryId": "users/1", "itemKey": item_key}],
                "visibility": "workspace"
            }),
        )
        .await
        .check_ok();

    let dav_token = member
        .post(
            "/users/me/dav-tokens",
            &json!({"name": "sweep-dav", "scopes": ["dav"], "orgId": org_id}),
        )
        .await
        .value();
    let raw_token = text(&dav_token, "token");
    let put = reqwest::Client::new()
        .put(format!("{}/dav/personal/sweep-paper.pdf", server.base_url))
        .basic_auth("member", Some(&raw_token))
        .header("Content-Type", "application/pdf")
        .body("%PDF-1.7\n%%EOF\n")
        .send()
        .await
        .expect("dav PUT");
    assert!(put.status().is_success(), "dav PUT status {}", put.status());
    let member_id = member.me().await.id;
    let org_store = server.app.store().for_org(org_id).expect("org store");
    let root = org_store
        .ensure_personal_root(&member_id)
        .await
        .expect("personal root");
    let node = org_store
        .resolve_dav_path(&root.id, &["sweep-paper.pdf"])
        .await
        .expect("resolve dav node")
        .target
        .expect("dav node exists");

    let card_cite = founder
        .post(
            &format!("{at}/cards/{card_id}/citations"),
            &json!({"ownerId": member_id, "libraryId": "users/1", "itemKey": item_key, "page": 1, "quote": "card quote"}),
        )
        .await
        .value();
    let block_cite = founder
        .post(
            &format!("{at}/containers/{board}/blocks/{card_id}/citations"),
            &json!({"ownerId": member_id, "libraryId": "users/1", "itemKey": item_key, "page": 2, "quote": "block quote"}),
        )
        .await
        .value();

    LibraryFixtures {
        item_key,
        dav_node_id: node.id,
        card_citation: text(&card_cite, "id"),
        block_citation: text(&block_cite, "id"),
    }
}

//! `MOVE` between containers.

use fvoci_model::PageNode;
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::dav_client::issue_dav_token;
use crate::dav_vault_helpers::{Held, Mount, TableGate, private};

pub(super) async fn editor(ts: &TestServer) -> (String, String) {
    let pinned = json!({"name": "Moves", "workspaceId": TEST_WORKSPACE_ID});
    let tok = issue_dav_token(&ts.client, pinned).await.token;
    (format!("/dav/vault/w/{TEST_WORKSPACE_ID}"), tok)
}

/// Overwriting the destination and trashing the source are two transactions, so a `MOVE`
/// that fails between them could not give the destination back what it had: it is refused
/// before either, and neither note changes.
#[tokio::test]
async fn dav_vault_r3_move_onto_a_note_of_another_container_changes_neither() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "wikis", "From").await;
    private(&ts, "wikis", "To").await;
    let (src, dst) = (format!("{base}/From/Note.md"), format!("{base}/To/Note.md"));
    dav.check("PUT", &src, b"source text\n", StatusCode::CREATED)
        .await;
    dav.check("PUT", &dst, b"kept text\n", StatusCode::CREATED)
        .await;
    let before = (dav.text_at(&src).await, dav.text_at(&dst).await);

    let refusals: [(&[(&str, &str)], StatusCode); 3] = [
        (&[("overwrite", "T")], StatusCode::CONFLICT),
        // Without the header a `MOVE` overwrites (RFC 4918 §10.6).
        (&[], StatusCode::CONFLICT),
        (&[("overwrite", "F")], StatusCode::PRECONDITION_FAILED),
    ];
    for (overwrite, want) in refusals {
        let headers = [&[("destination", dst.as_str())], overwrite].concat();
        let refused = dav.send_hdr("MOVE", &src, &headers, &[]).await;
        assert_eq!(refused.status, want, "MOVE with {overwrite:?}");
        if want == StatusCode::CONFLICT {
            let why = refused.text();
            assert!(why.contains("delete the destination first"), "{why}");
        }
        let after = (dav.text_at(&src).await, dav.text_at(&dst).await);
        assert_eq!(after, before, "MOVE with {overwrite:?} changed a note");
    }

    // What the refusal says to do works, and a `COPY`, one write, still overwrites.
    let onto = [("destination", dst.as_str()), ("overwrite", "T")];
    dav.check_hdr("COPY", &src, &onto, &[], StatusCode::NO_CONTENT)
        .await;
    assert!(dav.text_at(&dst).await.contains("source text"));
    dav.check("DELETE", &dst, &[], StatusCode::NO_CONTENT).await;
    dav.mv(&src, &dst, StatusCode::CREATED).await;
    assert!(dav.text_at(&dst).await.contains("source text"));
    dav.check("GET", &src, &[], StatusCode::NOT_FOUND).await;
    ts.teardown().await;
}

/// A `MOVE` whose source cannot be trashed takes back what it wrote at the destination.
#[tokio::test]
async fn dav_vault_r3_move_to_another_container_that_fails_leaves_the_note_where_it_was() {
    let ts = Setup::native().start().await.init_basic().await;
    let (base, tok) = editor(&ts).await;
    let dav = Mount::new(&ts, &tok);
    private(&ts, "wikis", "From").await;
    let to = private(&ts, "wikis", "To").await;
    let (src, dst) = (format!("{base}/From/Note.md"), format!("{base}/To/Note.md"));
    dav.check("PUT", &src, b"source text\n", StatusCode::CREATED)
        .await;
    let pages_of_to = async || -> Vec<PageNode> {
        let pages = format!("{TEST_WS}/wikis/{}/pages", to.id);
        ts.client.get(&pages).await.ok_json()
    };
    let gate = TableGate::hold(&ts, "deleted_blocks", Held::ForWrites).await;
    let to_dst = [("destination", dst.as_str())];
    let (answer, ()) = tokio::join!(dav.send_hdr("MOVE", &src, &to_dst, &[]), async {
        gate.reached().await;
        assert_eq!(pages_of_to().await.len(), 1, "written before the trashing");
        gate.fail_waiting().await;
        gate.open().await;
    });
    assert_eq!(answer.status, StatusCode::INTERNAL_SERVER_ERROR, "MOVE");
    assert!(dav.text_at(&src).await.contains("source text"));
    dav.check("GET", &dst, &[], StatusCode::NOT_FOUND).await;
    let pages = pages_of_to().await;
    assert!(pages.is_empty(), "the copy was taken back: {pages:?}");
    ts.teardown().await;
}

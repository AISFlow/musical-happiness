//! What refuses a `PUT` before its locks are read, and a `GET` or a `HEAD` by `If-Match`.

use fvoci_model::dav::{DavRootKind, DavTokenAccess, DavTokenScope, DavTokenScopes};
use fvoci_model::{OrgKind, new_id};

use super::*;
use crate::api::etag::{IF_MATCH_FIELDS, if_match_headers, if_match_matches, if_match_tags};
use crate::app::App;
use crate::app::dav::VerifiedDavToken;

/// A node of a personal tree whose tag is `abc123`.
fn node(kind: DavNodeKind) -> DavNode {
    DavNode {
        id: "node".to_owned(),
        org_id: "org".to_owned(),
        root_kind: DavRootKind::Personal,
        owner_id: Some("owner".to_owned()),
        workspace_id: None,
        parent_id: Some("root".to_owned()),
        name: "note.txt".to_owned(),
        kind,
        blob_id: None,
        size: 0,
        etag: "abc123".to_owned(),
        content_type: "text/plain".to_owned(),
        display_name: None,
        is_metadata_hidden: false,
        created_by: None,
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn if_match_of_a_put_is_met_by_the_tag_of_the_file_in_a_well_made_list() {
    const FAILED: Option<StatusCode> = Some(StatusCode::PRECONDITION_FAILED);
    let file = node(DavNodeKind::Resource);
    assert_eq!(
        put_refusal(&HeaderMap::new(), Some(&file)),
        None,
        "no field"
    );
    assert_eq!(put_refusal(&HeaderMap::new(), None), None, "a new file");
    for (field, names) in IF_MATCH_FIELDS {
        let asked = if_match_headers(field, "\"abc123\"");
        let met = if names { None } else { FAILED };
        assert_eq!(put_refusal(&asked, Some(&file)), met, "{field:?}");
        assert_eq!(put_refusal(&asked, None), FAILED, "no file: {field:?}");
    }
    let folder = node(DavNodeKind::Collection);
    let over_a_folder = put_refusal(&if_match_headers("*", ""), Some(&folder));
    assert_eq!(over_a_folder, Some(StatusCode::METHOD_NOT_ALLOWED));
}

/// A tag may hold a byte that is no text (`obs-text`, RFC 9110 §8.8.3), which no row of
/// [`IF_MATCH_FIELDS`] brings: a `str` is UTF-8. The current tag beside one is named still.
#[test]
fn if_match_names_the_tag_beside_one_that_is_no_text() {
    let mut asked = HeaderMap::new();
    let field = HeaderValue::from_bytes(b"\"\xe9\", \"abc123\"").expect("a field value");
    asked.insert(IF_MATCH, field);
    assert!(if_match_matches(&asked, "\"abc123\""), "before the body");
    assert_eq!(if_match_tags(&asked), ["\"abc123\""], "under the lock");
    let file = node(DavNodeKind::Resource);
    assert_eq!(put_refusal(&asked, Some(&file)), None, "a PUT over it");
}

/// The root of a workspace's tree, read by a member of the workspace, through the handler.
#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn if_match_of_a_get_or_head_is_met_by_the_tag_of_what_is_read() {
    Box::pin(App::with_test_upload_org(1, |app| async move {
        let shown = app.test_pages_that_show_files().await;
        let org = app.organization().await.expect("the test's organization");
        let verified = VerifiedDavToken {
            token_id: new_id(),
            org_id: org.id,
            org_kind: OrgKind::Shared,
            user_id: shown.reader.user_id.clone(),
            workspace_id: None,
            scopes: DavTokenScopes::try_new([DavTokenScope::Dav]).expect("a scope"),
            access: DavTokenAccess::ReadOnly,
            app: app.clone(),
        };
        let root = app.resolve_workspace_dav_root(&verified, &shown.workspace);
        let root_access = root.await.expect("the root of the workspace's tree");
        let tag = EntityTag::strong(&root_access.root.etag).expect("a tag");
        let ctx = DavContext {
            root_app: app,
            verified,
            root_access,
            base_path: "/dav".to_owned(),
            namespace_prefix: Vec::new(),
            segments: Vec::new(),
            peer: None,
        };
        let unasked = handle_get_or_head(&ctx, ReadKind::Get, &HeaderMap::new()).await;
        assert_eq!(unasked.status(), StatusCode::OK, "no field");
        for (field, names) in IF_MATCH_FIELDS {
            let asked = if_match_headers(field, &tag.to_string());
            let met = if names {
                StatusCode::OK
            } else {
                StatusCode::PRECONDITION_FAILED
            };
            for kind in [ReadKind::Get, ReadKind::Head] {
                let answer = handle_get_or_head(&ctx, kind, &asked).await;
                assert_eq!(answer.status(), met, "{kind:?} with {field:?}");
            }
        }
    }))
    .await;
}

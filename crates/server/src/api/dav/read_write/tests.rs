//! What refuses a `PUT` before its locks are read.

use fvoci_model::dav::DavRootKind;

use super::*;
use crate::api::etag::{IF_MATCH_FIELDS, if_match_headers};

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

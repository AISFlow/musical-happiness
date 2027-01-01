//! A scratch write's `If-Match`, held to the runtime that checks it again under its lock.

use axum::http::header::IF_MATCH;

use super::guard::parse_etag_match_spec;
use crate::api::etag::{IF_MATCH_FIELDS, if_match_headers};
use crate::app::dav_vault::{
    ScratchClass, ScratchError, ScratchKey, ScratchPutGuard, VaultRuntime,
};

/// A write over a scratch file whose `If-Match` names the file's tag replaces it, which the
/// `PUT` answers `204`; one whose list names another tag, a weak one or is not well made is
/// refused as a precondition, its `412`. The tag is the runtime's own, in its quotes.
#[test]
fn if_match_of_a_scratch_write_is_met_under_the_lock_by_the_tag_of_the_file() {
    let runtime = VaultRuntime::default();
    let put = |bytes: String, guard: &ScratchPutGuard<'_>| {
        let key = ScratchKey::new("org", "workspace", "user", ".DS_Store");
        runtime.put_scratch(key, ScratchClass::Metadata, bytes.into_bytes(), 0, guard)
    };
    let made = put("made".to_owned(), &ScratchPutGuard::default());
    let (created, mut etag) = made.expect("a file where none was");
    assert!(created, "nothing was there");
    let fields = IF_MATCH_FIELDS.into_iter().chain([("\"stale\"", false)]);
    for (field, names) in fields {
        let asked = if_match_headers(field, &format!("\"{etag}\""));
        let guard = ScratchPutGuard {
            if_match: parse_etag_match_spec(&asked, &IF_MATCH),
            ..ScratchPutGuard::default()
        };
        // A write let through changes the file, and its tag with it.
        match put(format!("after {field}"), &guard) {
            Ok((false, replaced)) if names => etag = replaced,
            Err(ScratchError::PreconditionFailed) if !names => {}
            other => panic!("{field:?} was answered {other:?}"),
        }
    }
}

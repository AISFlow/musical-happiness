use serde_json::json;

use super::*;

const AUTHOR: &str = "01950000-0000-7000-8000-000000000001";
const ORG: &str = "01950000-0000-7000-8000-0000000000aa";
const WIKI: &str = "01950000-0000-7000-8000-0000000000bb";
const PAGE: &str = "01950000-0000-7000-8000-0000000000cc";
const AT: i64 = 1_765_000_123_456;

fn attachment(name: &str, sha: char) -> SealedAttachment {
    SealedAttachment {
        name: name.to_owned(),
        file_id: format!("01950000-0000-7000-8000-00000000000{sha}"),
        file_version: 1,
        blob_id: None,
        sha256: sha.to_string().repeat(64),
    }
}

fn body(document: &serde_json::Value) -> Body {
    Body::from_stored(document.clone())
}

fn digest(body_json: &str, attachments: &[SealedAttachment], version: i64) -> String {
    compute_revision_seal_digest(&SealDigestInput {
        org_id: ORG,
        wiki_id: WIKI,
        page_id: PAGE,
        version,
        body_json,
        attachments,
        sealed_at: AT,
        author_id: AUTHOR,
    })
    .expect("a time RFC3339 writes")
}

/// The body is hashed as stored: key order and Unicode composition do not change the
/// digest, attachment order does not either, and every other input does.
#[test]
fn the_digest_binds_the_stored_body_the_revision_and_its_attachments() {
    let composed = body(&json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "caf\u{00e9}"}]}]}));
    let decomposed = body(&json!({"content": [
        {"content": [{"text": "cafe\u{0301}", "type": "text"}], "type": "paragraph"}],
        "type": "doc"}));
    let (a, b) = (attachment("a.png", 'a'), attachment("b.png", 'b'));
    let one = digest(
        &canonical_body_json(Some(&composed)),
        &[a.clone(), b.clone()],
        3,
    );
    let same = digest(
        &canonical_body_json(Some(&decomposed)),
        &[b.clone(), a.clone()],
        3,
    );
    assert_eq!(
        one, same,
        "composition, key and attachment order are not hashed"
    );
    assert_eq!(one.len(), 64, "64 lowercase hex characters");

    let broken_cell = body(&json!({"type": "doc", "content": [{"type": "paragraph",
        "content": [{"type": "text", "text": "1"}, {"type": "hardBreak"},
            {"type": "text", "text": "0 mg"}]}]}));
    let joined_cell = body(&json!({"type": "doc", "content": [{"type": "paragraph",
        "content": [{"type": "text", "text": "10 mg"}]}]}));
    assert_ne!(
        canonical_body_json(Some(&broken_cell)),
        canonical_body_json(Some(&joined_cell)),
        "a break the Markdown drops is in the hashed body"
    );
    let body_json = canonical_body_json(Some(&composed));
    for (changed, what) in [
        (
            digest(&body_json, std::slice::from_ref(&a), 3),
            "an attachment left out",
        ),
        (
            digest(&body_json, &[a.clone(), b.clone()], 4),
            "another version",
        ),
        (digest("null", &[a.clone(), b.clone()], 3), "another body"),
    ] {
        assert_ne!(one, changed, "{what} changes the digest");
    }
    let mut swapped = b;
    swapped.sha256 = a.sha256.clone();
    assert_ne!(
        one,
        digest(&body_json, &[a, swapped], 3),
        "which file holds which bytes is hashed"
    );
}

#[test]
fn format_rfc3339_millis_is_stable_and_refuses_what_it_cannot_write() {
    assert_eq!(
        format_sealed_at_rfc3339(0).as_deref(),
        Ok("1970-01-01T00:00:00.000Z")
    );
    assert_eq!(
        format_sealed_at_rfc3339(1_735_689_600_789).as_deref(),
        Ok("2025-01-01T00:00:00.789Z")
    );
    assert_eq!(
        format_sealed_at_rfc3339(i64::MAX),
        Err(SealTimeError(i64::MAX)),
        "a time past year 9999 is refused, not written as 1970"
    );
}

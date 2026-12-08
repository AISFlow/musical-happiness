use std::time::Duration;

use jiff::Timestamp;

use super::*;
use crate::header::Depth;
use crate::token::{EntityTag, LockToken};
use crate::xml::live::{HttpTime, LiveName, LockScope, ResourceKind, TimeError};
use crate::xml::read::{Item, Reader};
use crate::xml::value::Node;
use crate::{LockRequest, PropertyUpdate};

const HEAD: &str = r#"<?xml version="1.0" encoding="utf-8"?>"#;

fn text(body: Vec<u8>) -> String {
    let text = String::from_utf8(body).expect("UTF-8");
    let mut reader = Reader::new(text.as_bytes()).expect("small");
    while !matches!(
        reader.next().expect("well-formed by this crate's reader"),
        Item::Eof
    ) {}
    text.strip_prefix(HEAD).expect("a declaration").to_owned()
}

fn href(path: &[&str]) -> Href {
    Href::resource(path).expect("names")
}

fn time(text: &str) -> HttpTime {
    let timestamp: Timestamp = text.parse().expect("a timestamp");
    HttpTime::try_from(timestamp).expect("after the year 0")
}

#[test]
fn propstats_are_grouped_by_status_in_the_order_of_their_codes() {
    let etag = EntityTag::strong("v1").expect("a tag");
    let missing = PropertyName::read("urn:x".into(), "missing".into());
    let found = |prop| PropResult {
        prop,
        status: Status::Ok,
        error: None,
    };
    let results = [
        PropResult {
            prop: Prop::Name(&missing),
            status: Status::NotFound,
            error: None,
        },
        found(Prop::Live(LiveProperty::GetEtag(&etag))),
        found(Prop::Live(LiveProperty::ResourceType(
            ResourceKind::Collection,
        ))),
        found(Prop::Live(LiveProperty::QuotaUsedBytes(42))),
    ];
    let mut multistatus = MultiStatus::new();
    multistatus
        .properties(&Href::collection(["dav", "a b"]).expect("names"), &results)
        .expect("within the bound");
    assert_eq!(
        text(multistatus.finish().expect("within the bound")),
        concat!(
            r#"<D:multistatus xmlns:D="DAV:"><D:response xmlns:n0="urn:x">"#,
            r#"<D:href>/dav/a%20b/</D:href>"#,
            r#"<D:propstat><D:prop><D:getetag>"v1"</D:getetag>"#,
            r#"<D:resourcetype><D:collection/></D:resourcetype>"#,
            r#"<D:quota-used-bytes>42</D:quota-used-bytes></D:prop>"#,
            r#"<D:status>HTTP/1.1 200 OK</D:status></D:propstat>"#,
            r#"<D:propstat><D:prop><n0:missing/></D:prop>"#,
            r#"<D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>"#,
            r#"</D:response></D:multistatus>"#,
        )
    );
}

#[test]
fn a_failed_proppatch_carries_its_condition_and_424_for_the_rest() {
    let body = br#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><D:getetag>x</D:getetag><y xmlns="">1</y></D:prop></D:set></D:propertyupdate>"#;
    let update = PropertyUpdate::parse(body).expect("reads");
    let results: Vec<PropResult<'_>> = update
        .changes()
        .iter()
        .map(|change| {
            let protected = change.name().live().is_some();
            PropResult {
                prop: Prop::Name(change.name()),
                status: if protected {
                    Status::Forbidden
                } else {
                    Status::FailedDependency
                },
                error: protected.then_some(Precondition::CannotModifyProtectedProperty),
            }
        })
        .collect();
    let mut multistatus = MultiStatus::new();
    multistatus
        .properties(&href(&["f"]), &results)
        .expect("within the bound");
    assert_eq!(
        text(multistatus.finish().expect("within the bound")),
        concat!(
            r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/f</D:href>"#,
            r#"<D:propstat><D:prop><D:getetag/></D:prop><D:status>HTTP/1.1 403 Forbidden</D:status>"#,
            r#"<D:error><D:cannot-modify-protected-property/></D:error></D:propstat>"#,
            r#"<D:propstat><D:prop><y/></D:prop><D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat>"#,
            r#"</D:response></D:multistatus>"#,
        )
    );
}

#[test]
fn a_member_that_failed_as_a_whole_gets_its_status_and_condition() {
    let mut multistatus = MultiStatus::default();
    let locked = href(&["c", "locked.txt"]);
    multistatus
        .status(
            &locked,
            Status::Locked,
            Some(&Precondition::LockTokenSubmitted(locked.clone())),
        )
        .expect("within the bound");
    multistatus
        .properties(&href(&["c", "x"]), &[])
        .expect("within the bound");
    assert_eq!(
        text(multistatus.finish().expect("within the bound")),
        concat!(
            r#"<D:multistatus xmlns:D="DAV:"><D:response><D:href>/c/locked.txt</D:href>"#,
            r#"<D:status>HTTP/1.1 423 Locked</D:status><D:error><D:lock-token-submitted>"#,
            r#"<D:href>/c/locked.txt</D:href></D:lock-token-submitted></D:error></D:response>"#,
            r#"<D:response><D:href>/c/x</D:href><D:propstat><D:prop/>"#,
            r#"<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>"#,
        )
    );
}

#[test]
fn each_precondition_is_an_error_body() {
    let cases = [
        (
            Precondition::PropfindFiniteDepth,
            "<D:propfind-finite-depth/>",
        ),
        (Precondition::ValidResourceType, "<D:valid-resourcetype/>"),
        (Precondition::QuotaNotExceeded, "<D:quota-not-exceeded/>"),
        (
            Precondition::SufficientDiskSpace,
            "<D:sufficient-disk-space/>",
        ),
        (
            Precondition::NoExternalEntities,
            "<D:no-external-entities/>",
        ),
        (
            Precondition::LockTokenMatchesRequestUri,
            "<D:lock-token-matches-request-uri/>",
        ),
        (
            Precondition::NoConflictingLock(None),
            "<D:no-conflicting-lock/>",
        ),
        (
            Precondition::NoConflictingLock(Some(href(&["r"]))),
            "<D:no-conflicting-lock><D:href>/r</D:href></D:no-conflicting-lock>",
        ),
    ];
    for (precondition, inside) in cases {
        assert_eq!(
            text(precondition.to_body()),
            format!(r#"<D:error xmlns:D="DAV:">{inside}</D:error>"#),
        );
    }
}

#[test]
fn mkcol_response_writes_the_example_of_rfc_5689() {
    let resourcetype = LiveName::ResourceType.name();
    let displayname = LiveName::DisplayName.name();
    let body = mkcol_response(&[
        PropResult {
            prop: Prop::Name(displayname),
            status: Status::FailedDependency,
            error: None,
        },
        PropResult {
            prop: Prop::Name(resourcetype),
            status: Status::Forbidden,
            error: Some(Precondition::ValidResourceType),
        },
    ]);
    assert_eq!(
        text(body),
        concat!(
            r#"<D:mkcol-response xmlns:D="DAV:"><D:propstat><D:prop><D:resourcetype/></D:prop>"#,
            r#"<D:status>HTTP/1.1 403 Forbidden</D:status><D:error><D:valid-resourcetype/></D:error>"#,
            r#"</D:propstat><D:propstat><D:prop><D:displayname/></D:prop>"#,
            r#"<D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat></D:mkcol-response>"#,
        )
    );
}

#[test]
fn a_lock_is_given_back_with_its_owner_as_the_client_wrote_it() {
    let lockinfo = br#"<lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype><owner><href>http://example.org/~ejw/contact.html</href></owner></lockinfo>"#;
    let LockRequest::New(info) = LockRequest::parse(lockinfo).expect("reads") else {
        panic!("a new lock");
    };
    let token = LockToken::from_id("0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").expect("an id");
    let root = href(&["dav", "w", "doc.txt"]);
    let lock = ActiveLock {
        scope: info.scope(),
        depth: Depth::Infinity,
        owner: info.owner(),
        timeout: Duration::from_secs(3600),
        token: &token,
        root: &root,
    };
    assert_eq!(
        text(lock_response(&[lock]).expect("within lock bound")),
        concat!(
            r#"<D:prop xmlns:D="DAV:"><D:lockdiscovery><D:activelock>"#,
            r#"<D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype>"#,
            r#"<D:depth>infinity</D:depth><p0:owner xmlns:p0="DAV:">"#,
            r#"<p0:href>http://example.org/~ejw/contact.html</p0:href></p0:owner>"#,
            r#"<D:timeout>Second-3600</D:timeout><D:locktoken><D:href>"#,
            r#"urn:uuid:0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b</D:href></D:locktoken>"#,
            r#"<D:lockroot><D:href>/dav/w/doc.txt</D:href></D:lockroot>"#,
            r#"</D:activelock></D:lockdiscovery></D:prop>"#,
        )
    );
    assert_eq!(
        text(lock_response(&[]).expect("empty lock list")),
        r#"<D:prop xmlns:D="DAV:"><D:lockdiscovery/></D:prop>"#
    );
}

#[test]
fn live_values_are_written_as_their_definitions_say() {
    let created = time("2026-12-06T01:02:03.456Z");
    let cases = [
        (
            LiveProperty::CreationDate(created),
            "<D:creationdate>2026-12-06T01:02:03Z</D:creationdate>",
        ),
        (
            LiveProperty::GetLastModified(created),
            "<D:getlastmodified>Sun, 06 Dec 2026 01:02:03 GMT</D:getlastmodified>",
        ),
        (
            LiveProperty::DisplayName("a < b & c"),
            "<D:displayname>a &lt; b &amp; c</D:displayname>",
        ),
        (
            LiveProperty::GetContentType("text/plain; charset=utf-8"),
            "<D:getcontenttype>text/plain; charset=utf-8</D:getcontenttype>",
        ),
        (
            LiveProperty::GetContentLength(0),
            "<D:getcontentlength>0</D:getcontentlength>",
        ),
        (
            LiveProperty::QuotaAvailableBytes(u64::MAX),
            "<D:quota-available-bytes>18446744073709551615</D:quota-available-bytes>",
        ),
        (
            LiveProperty::ResourceType(ResourceKind::Resource),
            "<D:resourcetype/>",
        ),
        (
            LiveProperty::SupportedLock,
            concat!(
                "<D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope>",
                "<D:locktype><D:write/></D:locktype></D:lockentry><D:lockentry><D:lockscope>",
                "<D:shared/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockentry>",
                "</D:supportedlock>",
            ),
        ),
    ];
    for (live, want) in cases {
        let mut xml = Xml::fragment();
        live.write(&mut xml);
        let got = String::from_utf8(xml.into_bytes()).expect("UTF-8");
        assert_eq!(got, want, "{:?}", live.name());
    }
    assert_eq!(created.to_string(), "Sun, 06 Dec 2026 01:02:03 GMT");
    let before_year_0: Timestamp = "-000001-12-31T00:00:00Z".parse().expect("a timestamp");
    assert_eq!(HttpTime::try_from(before_year_0), Err(TimeError));
}

#[test]
fn a_character_xml_cannot_hold_is_written_as_the_replacement_character() {
    let mut multistatus = MultiStatus::new();
    let results = [PropResult {
        prop: Prop::Live(LiveProperty::DisplayName("a\u{fffe}b\u{1}c\rd")),
        status: Status::Ok,
        error: None,
    }];
    (multistatus.properties(&href(&["f"]), &results)).expect("within the bound");
    let answer = multistatus.finish().expect("within the bound");
    let mut reader = Reader::new(&answer).expect("small");
    let root = reader.root().expect("a root");
    let mut texts = Vec::new();
    let mut stack = vec![reader.element(root).expect("XML a reader takes")];
    while let Some(element) = stack.pop() {
        for child in element.children {
            match child {
                Node::Element(child) => stack.push(child),
                Node::Text(text) => texts.push(text),
            }
        }
    }
    assert!(
        texts.iter().any(|text| text == "a\u{fffd}b\u{fffd}c\rd"),
        "{texts:?}"
    );
    let mut xml = Xml::fragment();
    xml.empty("a", &[("b", "x\u{ffff}y")]);
    let written = String::from_utf8(xml.into_bytes()).expect("UTF-8");
    assert_eq!(written, "<a b=\"x\u{fffd}y\"/>");
}

#[test]
fn live_names_read_back_and_quota_stays_out_of_allprop() {
    for live in LiveName::ALL {
        assert_eq!(live.name().live(), Some(live), "{live:?}");
        assert_eq!(live.name().namespace(), DAV);
    }
    let not_dav = PropertyName::read("urn:x".into(), "getetag".into());
    assert_eq!(not_dav.live(), None);
    let in_allprop: Vec<LiveName> = LiveName::ALL
        .into_iter()
        .filter(|live| !live.is_in_allprop())
        .collect();
    assert_eq!(
        in_allprop,
        [LiveName::QuotaAvailableBytes, LiveName::QuotaUsedBytes]
    );
    let dead = Property::from_xml(r#"<p0:x xmlns:p0="urn:x">v</p0:x>"#).expect("reads");
    let mut multistatus = MultiStatus::new();
    multistatus
        .properties(
            &href(&["d"]),
            &[PropResult {
                prop: Prop::Dead(&dead),
                status: Status::Ok,
                error: None,
            }],
        )
        .expect("within the bound");
    assert!(text(multistatus.finish().expect("within the bound")).contains(dead.as_xml()));
}

#[test]
fn streamed_response_matches_multistatus_bytes_exactly() {
    let etag = EntityTag::strong("v2").expect("a tag");
    let dead = Property::from_xml(r#"<p0:note xmlns:p0="urn:n">hi</p0:note>"#).expect("reads");
    let missing = PropertyName::read("urn:m".into(), "absent".into());
    let results = [
        PropResult {
            prop: Prop::Live(LiveProperty::GetEtag(&etag)),
            status: Status::Ok,
            error: None,
        },
        PropResult {
            prop: Prop::Dead(&dead),
            status: Status::Ok,
            error: None,
        },
        PropResult {
            prop: Prop::Name(&missing),
            status: Status::NotFound,
            error: None,
        },
    ];
    let target = Href::resource(["dav", "personal", "a.txt"]).expect("href");
    let mut ms = MultiStatus::new();
    ms.properties(&target, &results).expect("within bound");
    let expected = ms.finish().expect("finishes");

    let mut streamed = Vec::new();
    streamed.extend_from_slice(MULTISTATUS_OPEN);
    streamed.extend_from_slice(
        &encode_properties_response(&target, &results).expect("single response fits"),
    );
    streamed.extend_from_slice(MULTISTATUS_CLOSE);
    assert_eq!(streamed, expected);
}

#[test]
fn lock_response_caps_shared_locks_per_resource() {
    let token = LockToken::from_id("0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").expect("id");
    let root = href(&["dav", "personal", "shared.txt"]);
    let lock = ActiveLock {
        scope: LockScope::Shared,
        depth: Depth::Zero,
        owner: None,
        timeout: Duration::from_secs(600),
        token: &token,
        root: &root,
    };
    let at_cap = vec![lock; MAX_SHARED_LOCKS];
    assert!(lock_response(&at_cap).is_ok());

    let over_cap = vec![lock; MAX_SHARED_LOCKS + 1];
    let err = lock_response(&over_cap).expect_err("over shared lock cap");
    assert_eq!(err, LockResponseError::TooManyLocks);
    assert_eq!(err.status(), Status::InsufficientStorage);
}

use super::*;
use crate::xml::Status;
use crate::xml::name::DAV;
use crate::xml::value::{Element, write_element};
use crate::xml::write::{D, Xml};

mod round_trip;

fn dav(local: &str) -> PropertyName {
    PropertyName::read(DAV.into(), local.into())
}

fn name(namespace: &str, local: &str) -> PropertyName {
    PropertyName::read(namespace.into(), local.into())
}

/// A request body as a client writes it, the prefix of `DAV:` declared on its root.
fn body(root: &str, inside: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0" encoding="utf-8"?><D:{root} xmlns:D="DAV:">{inside}</D:{root}>"#)
        .into_bytes()
}

#[test]
fn an_empty_propfind_is_allprop_and_include_adds_to_it() {
    assert_eq!(
        Propfind::parse(b"").expect("reads"),
        Propfind::AllProp {
            include: Vec::new()
        }
    );
    let read = Propfind::parse(&body(
        "propfind",
        "<D:allprop/><D:include><D:supported-live-property-set/><x:a xmlns:x='urn:x'/></D:include>",
    ));
    assert_eq!(
        read.expect("reads"),
        Propfind::AllProp {
            include: vec![dav("supported-live-property-set"), name("urn:x", "a")]
        }
    );
    assert_eq!(
        Propfind::parse(&body("propfind", "<D:propname/>")).expect("reads"),
        Propfind::PropName
    );
}

#[test]
fn propfind_names_are_read_namespace_exact_in_order() {
    let inside = r#"
        <D:prop>
          <D:getetag/>
          <getetag xmlns="DAV:"/>
          <x:getetag xmlns:x="urn:not-dav"/>
          <nullns xmlns=""/>
          <D:displayname>ignored content</D:displayname>
        </D:prop>
        <y:unknown xmlns:y="urn:y"><D:allprop/></y:unknown>"#;
    let read = Propfind::parse(&body("propfind", inside)).expect("reads");
    assert_eq!(
        read,
        Propfind::Prop(vec![
            dav("getetag"),
            dav("getetag"),
            name("urn:not-dav", "getetag"),
            name("", "nullns"),
            dav("displayname"),
        ]),
        "an unknown element is passed over with what it holds"
    );
}

#[test]
fn a_propfind_that_asks_for_none_or_two_is_invalid() {
    let cases = [
        "",
        "<D:prop/><D:allprop/>",
        "<D:propname/><D:propname/>",
        "<D:prop/><D:include/>",
        "<D:allprop/><D:include/><D:include/>",
        "<x:prop xmlns:x='urn:x'/>",
    ];
    for inside in cases {
        let read = Propfind::parse(&body("propfind", inside));
        assert!(
            matches!(read, Err(BodyError::Invalid(_))),
            "{inside:?}: {read:?}"
        );
    }
    let other_root = Propfind::parse(br#"<propfind xmlns="urn:not-dav"><prop/></propfind>"#);
    assert!(matches!(other_root, Err(BodyError::Invalid(_))));
    // `litmus`'s propfind_invalid and propfind_invalid2: 400 both.
    let litmus: [&[u8]; 2] = [
        b"<foo>",
        br#"<D:propfind xmlns:D="DAV:"><D:prop><bar:foo xmlns:bar=""/></D:prop></D:propfind>"#,
    ];
    for body in litmus {
        let refused = Propfind::parse(body).expect_err("refused");
        assert_eq!(refused.status(), Status::BadRequest, "{refused:?}");
    }
}

#[test]
fn proppatch_keeps_document_order_across_sets_and_removes() {
    let inside = r#"
        <D:set><D:prop><Z:a xmlns:Z="urn:z">1</Z:a><Z:b xmlns:Z="urn:z">2</Z:b></D:prop></D:set>
        <D:remove><D:prop><Z:a xmlns:Z="urn:z"/></D:prop></D:remove>
        <D:set><D:prop><D:displayname>Report</D:displayname></D:prop></D:set>"#;
    let update = PropertyUpdate::parse(&body("propertyupdate", inside)).expect("reads");
    let summary: Vec<(String, Option<&str>)> = update
        .changes()
        .iter()
        .map(|change| match change {
            PropertyChange::Set(property) => (property.name().to_string(), property.text()),
            PropertyChange::Remove(name) => (format!("-{name}"), None),
            PropertyChange::TooLarge(name) => (format!("!{name}"), None),
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("{urn:z}a".to_owned(), Some("1")),
            ("{urn:z}b".to_owned(), Some("2")),
            ("-{urn:z}a".to_owned(), None),
            ("{DAV:}displayname".to_owned(), Some("Report")),
        ]
    );
}

#[test]
fn a_set_over_the_most_bytes_fails_alone_and_the_rest_still_read() {
    let big = "x".repeat(crate::MAX_PROPERTY_BYTES);
    let inside = format!(
        "<D:set><D:prop><Z:big xmlns:Z='urn:z'>{big}</Z:big><Z:small xmlns:Z='urn:z'>s</Z:small></D:prop></D:set>"
    );
    let update = PropertyUpdate::parse(&body("propertyupdate", &inside)).expect("reads");
    let changes = update.changes();
    assert_eq!(changes[0], PropertyChange::TooLarge(name("urn:z", "big")));
    assert!(matches!(&changes[1], PropertyChange::Set(property) if property.text() == Some("s")));
    assert_eq!(changes[0].name(), &name("urn:z", "big"));
}

#[test]
fn a_property_takes_the_language_in_scope_where_it_was_set() {
    let body = br#"<D:propertyupdate xmlns:D="DAV:" xml:lang="ko"><D:set><D:prop>
        <Z:a xmlns:Z="urn:z">x</Z:a><Z:b xmlns:Z="urn:z" xml:lang="en">y</Z:b>
        </D:prop></D:set></D:propertyupdate>"#;
    let update = PropertyUpdate::parse(body).expect("reads");
    let xml: Vec<&str> = update
        .changes()
        .iter()
        .filter_map(|change| match change {
            PropertyChange::Set(property) => Some(property.as_xml()),
            PropertyChange::Remove(_) | PropertyChange::TooLarge(_) => None,
        })
        .collect();
    assert_eq!(
        xml,
        [
            r#"<p0:a xmlns:p0="urn:z" xml:lang="ko">x</p0:a>"#,
            r#"<p0:b xmlns:p0="urn:z" xml:lang="en">y</p0:b>"#,
        ]
    );
}

#[test]
fn a_propertyupdate_without_an_instruction_is_invalid() {
    for inside in ["", "<D:prop/>", "<x:set xmlns:x='urn:x'/>"] {
        let read = PropertyUpdate::parse(&body("propertyupdate", inside));
        assert!(matches!(read, Err(BodyError::Invalid(_))), "{inside:?}");
    }
    let empty_set = PropertyUpdate::parse(&body("propertyupdate", "<D:set><D:prop/></D:set>"));
    assert_eq!(empty_set.expect("reads").changes().len(), 0);
    let two = "<D:prop><a xmlns='urn:x'>1</a></D:prop><D:prop><b xmlns='urn:x'>2</b></D:prop>";
    for (inside, why) in [
        ("<D:set/>".to_owned(), Unexpected::NoProp),
        (
            "<D:remove><x:prop xmlns:x='urn:x'/></D:remove>".to_owned(),
            Unexpected::NoProp,
        ),
        (format!("<D:set>{two}</D:set>"), Unexpected::TwoProps),
        (format!("<D:remove>{two}</D:remove>"), Unexpected::TwoProps),
    ] {
        let read = PropertyUpdate::parse(&body("propertyupdate", &inside));
        assert!(
            matches!(read, Err(BodyError::Invalid(cause)) if cause == why),
            "{inside:?}: {read:?}"
        );
    }
    assert!(matches!(
        PropertyUpdate::parse(b""),
        Err(BodyError::NotWellFormed(_))
    ));
}

#[test]
fn lockinfo_reads_its_scope_and_keeps_its_owner() {
    let inside = "<D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype>\
        <D:owner><D:href>mailto:a@example.com</D:href></D:owner>";
    let LockRequest::New(info) = LockRequest::parse(&body("lockinfo", inside)).expect("reads")
    else {
        panic!("a new lock");
    };
    assert_eq!(info.scope(), LockScope::Exclusive);
    assert_eq!(
        info.owner().map(Property::as_xml),
        Some(r#"<p0:owner xmlns:p0="DAV:"><p0:href>mailto:a@example.com</p0:href></p0:owner>"#)
    );
    let shared = "<D:locktype><D:future/><D:write/><x:y xmlns:x='urn:x'/></D:locktype>\
        <D:lockscope><D:shared/></D:lockscope>";
    let read = LockRequest::parse(&body("lockinfo", shared)).expect("reads");
    assert!(
        matches!(&read, LockRequest::New(info) if info.scope() == LockScope::Shared && info.owner().is_none()),
        "{read:?}"
    );
    assert_eq!(
        LockRequest::parse(b"").expect("reads"),
        LockRequest::Refresh
    );
}

#[test]
fn a_lockinfo_without_one_scope_and_a_write_type_is_invalid() {
    let scope = "<D:lockscope><D:exclusive/></D:lockscope>";
    let write = "<D:locktype><D:write/></D:locktype>";
    let cases = [
        write.to_owned(),
        scope.to_owned(),
        format!("{scope}<D:locktype><D:read/></D:locktype>"),
        format!("{scope}<D:locktype/>"),
        format!("{scope}<D:locktype><D:write/><D:write/></D:locktype>"),
        format!("{scope}{write}{write}"),
        format!("{scope}{scope}{write}"),
        format!("<D:lockscope><D:exclusive/><D:shared/></D:lockscope>{write}"),
        format!("<D:lockscope/>{write}"),
        format!("{scope}{write}<D:owner/><D:owner/>"),
    ];
    for inside in &cases {
        let read = LockRequest::parse(&body("lockinfo", inside));
        assert!(
            matches!(read, Err(BodyError::Invalid(_))),
            "{inside}: {read:?}"
        );
    }
    let big = "o".repeat(crate::MAX_PROPERTY_BYTES);
    let owner = format!("{scope}{write}<D:owner>{big}</D:owner>");
    let read = LockRequest::parse(&body("lockinfo", &owner));
    assert!(
        matches!(&read, Err(BodyError::PropertyTooLarge(name)) if name.is_dav("owner")),
        "{read:?}"
    );
}

/// RFC 5689 §3.4's body: a collection of a type this server does not make.
const SPECIAL_RESOURCE: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
   <D:mkcol xmlns:D="DAV:" xmlns:E="http://example.com/ns/">
     <D:set>
       <D:prop>
         <D:resourcetype>
           <D:collection/>
           <E:special-resource/>
         </D:resourcetype>
         <D:displayname>Special Resource</D:displayname>
       </D:prop>
     </D:set>
   </D:mkcol>"#;

#[test]
fn mkcol_tells_a_plain_collection_from_another_type() {
    let special = Mkcol::parse(SPECIAL_RESOURCE.as_bytes()).expect("reads");
    assert_eq!(special.resource_type(), MkcolType::Unsupported);
    let names: Vec<String> = special
        .changes()
        .iter()
        .map(|c| c.name().to_string())
        .collect();
    assert_eq!(names, ["{DAV:}resourcetype", "{DAV:}displayname"]);
    let plain =
        "<D:set><D:prop><D:resourcetype> <D:collection/> </D:resourcetype></D:prop></D:set>";
    let plain = Mkcol::parse(&body("mkcol", plain)).expect("reads");
    assert_eq!(plain.resource_type(), MkcolType::Collection);
    let unset = "<D:set><D:prop><D:displayname>x</D:displayname></D:prop></D:set>";
    let unset = Mkcol::parse(&body("mkcol", unset)).expect("reads");
    assert_eq!(unset.resource_type(), MkcolType::Collection);
    for odd in [
        "<D:resourcetype/>",
        "<D:resourcetype>x<D:collection/></D:resourcetype>",
    ] {
        let inside = format!("<D:set><D:prop>{odd}</D:prop></D:set>");
        let read = Mkcol::parse(&body("mkcol", &inside)).expect("reads");
        assert_eq!(read.resource_type(), MkcolType::Unsupported, "{odd}");
    }
}

#[test]
fn mkcol_takes_sets_alone() {
    let remove = "<D:remove><D:prop><D:displayname/></D:prop></D:remove>";
    assert!(matches!(
        Mkcol::parse(&body("mkcol", remove)),
        Err(BodyError::Invalid(Unexpected::RemoveInMkcol))
    ));
    assert!(matches!(
        Mkcol::parse(&body("mkcol", "")),
        Err(BodyError::Invalid(Unexpected::NoInstruction))
    ));
    assert!(matches!(
        Mkcol::parse(&body("mkcol", "<D:set/>")),
        Err(BodyError::Invalid(Unexpected::NoProp))
    ));
}

#[test]
fn a_body_of_another_root_is_400_and_only_a_well_formed_foreign_root_is_415_for_mkcol() {
    let set = "<D:set><D:prop/></D:set>";
    // Well-formed foreign (non-DAV:) roots answer 415 Unsupported Media Type.
    for refused in [
        Mkcol::parse(b"<foo/>"),
        Mkcol::parse(b"<mkcol xmlns='urn:not-dav'><set/></mkcol>"),
    ] {
        let refused = refused.expect_err("foreign root");
        assert!(matches!(refused, BodyError::NotMkcol), "{refused:?}");
        assert_eq!(refused.status(), Status::UnsupportedMediaType);
        assert_eq!(refused.status().code(), 415);
    }
    // A well-formed DAV: root other than DAV:mkcol answers 400 (not 415).
    let wrong_dav_root = Mkcol::parse(&body("propertyupdate", set)).expect_err("wrong DAV root");
    assert!(
        matches!(wrong_dav_root, BodyError::Invalid(Unexpected::Root)),
        "{wrong_dav_root:?}"
    );
    assert_eq!(wrong_dav_root.status(), Status::BadRequest);
    // Unclosed or otherwise malformed roots (even foreign ones!) MUST answer 400, never 415.
    for malformed in [
        b"<mkcol".as_slice(),
        b"<D:mkcol xmlns:D='DAV:'>".as_slice(),
        b"<foo>".as_slice(),
        b"<foo><bar></foo>".as_slice(),
        b"<foo/>trailing".as_slice(),
        b"<mkcol xmlns='urn:not-dav'>".as_slice(),
    ] {
        let err = Mkcol::parse(malformed).expect_err("malformed");
        assert_eq!(
            err.status(),
            Status::BadRequest,
            "{}: {err:?}",
            String::from_utf8_lossy(malformed)
        );
    }
    for refused in [
        Propfind::parse(&body("mkcol", "<D:allprop/>")).map(drop),
        PropertyUpdate::parse(&body("mkcol", set)).map(drop),
        LockRequest::parse(b"<foo/>").map(drop),
    ] {
        let refused = refused.expect_err("another root");
        assert!(
            matches!(refused, BodyError::Invalid(Unexpected::Root)),
            "{refused:?}"
        );
        assert_eq!(refused.status(), Status::BadRequest);
    }
}

/// Writes each request body back as a client would, for the round trips: the
/// server reads these bodies and writes none of them.
pub(super) mod written {
    use super::*;

    fn document(root: &str, inside: impl FnOnce(&mut Xml)) -> Vec<u8> {
        let mut xml = Xml::document();
        let name = format!("{D}:{root}");
        xml.start(&name, &[(&format!("xmlns:{D}"), DAV)]);
        inside(&mut xml);
        xml.end(&name);
        xml.into_bytes()
    }

    fn within(xml: &mut Xml, local: &str, inside: impl FnOnce(&mut Xml)) {
        let name = format!("{D}:{local}");
        xml.start(&name, &[]);
        inside(xml);
        xml.end(&name);
    }

    fn names(xml: &mut Xml, names: &[PropertyName]) {
        for name in names {
            let element = Element {
                name: name.clone(),
                attributes: Vec::new(),
                children: Vec::new(),
            };
            write_element(xml, &element);
        }
    }

    pub(crate) fn propfind(propfind: &Propfind) -> Vec<u8> {
        document("propfind", |xml| match propfind {
            Propfind::AllProp { include } => {
                xml.dav_empty("allprop");
                within(xml, "include", |xml| names(xml, include));
            }
            Propfind::PropName => xml.dav_empty("propname"),
            Propfind::Prop(asked) => within(xml, "prop", |xml| names(xml, asked)),
        })
    }

    fn changes(xml: &mut Xml, changes: &[PropertyChange]) {
        for change in changes {
            match change {
                PropertyChange::Set(property) => within(xml, "set", |xml| {
                    within(xml, "prop", |xml| property.write(xml));
                }),
                PropertyChange::Remove(name) => within(xml, "remove", |xml| {
                    within(xml, "prop", |xml| names(xml, std::slice::from_ref(name)));
                }),
                PropertyChange::TooLarge(_) => panic!("a set too large is not written back"),
            }
        }
    }

    pub(crate) fn update(update: &PropertyUpdate) -> Vec<u8> {
        document("propertyupdate", |xml| changes(xml, update.changes()))
    }

    pub(crate) fn mkcol(mkcol: &Mkcol) -> Vec<u8> {
        document("mkcol", |xml| changes(xml, mkcol.changes()))
    }

    pub(crate) fn lockinfo(info: &LockInfo) -> Vec<u8> {
        document("lockinfo", |xml| {
            within(xml, "lockscope", |xml| {
                xml.dav_empty(match info.scope() {
                    LockScope::Exclusive => "exclusive",
                    LockScope::Shared => "shared",
                });
            });
            within(xml, "locktype", |xml| xml.dav_empty("write"));
            if let Some(owner) = info.owner() {
                owner.write(xml);
            }
        })
    }
}

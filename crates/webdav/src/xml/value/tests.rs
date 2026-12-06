use super::*;
use crate::{PropertyChange, PropertyUpdate};

/// The properties a `PROPPATCH` body sets.
fn set(props: &str) -> Vec<Property> {
    let body = format!(
        r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop>{props}</D:prop></D:set></D:propertyupdate>"#
    );
    PropertyUpdate::parse(body.as_bytes())
        .expect("reads")
        .changes()
        .iter()
        .map(|change| match change {
            PropertyChange::Set(property) => property.clone(),
            PropertyChange::Remove(_) | PropertyChange::TooLarge(_) => panic!("a set"),
        })
        .collect()
}

#[test]
fn the_stored_form_declares_its_namespaces_and_drops_the_prefixes() {
    let [empty] = <[Property; 1]>::try_from(set(
        r#"<R:title xmlns:R="http://www.example.com/ns/"></R:title>"#,
    ))
    .expect("one");
    assert_eq!(
        empty.as_xml(),
        r#"<p0:title xmlns:p0="http://www.example.com/ns/"/>"#
    );
    assert_eq!(
        empty.text(),
        Some(""),
        "an empty property is there, and empty"
    );
    let [mixed] = <[Property; 1]>::try_from(set(
        r#"<x:author xmlns:x="http://example.com/ns"><x:name>Jane Doe</x:name>
<!-- Jane's contact info -->
<x:uri type="email" added="2005-11-26">mailto:jane.doe@example.com</x:uri></x:author>"#,
    ))
    .expect("one");
    assert_eq!(
        mixed.as_xml(),
        "<p0:author xmlns:p0=\"http://example.com/ns\"><p0:name>Jane Doe</p0:name>\n\n\
         <p0:uri type=\"email\" added=\"2005-11-26\">mailto:jane.doe@example.com</p0:uri></p0:author>"
    );
    assert_eq!(mixed.text(), None);
    assert_eq!(
        Property::from_xml(mixed.as_xml()).expect("reads back"),
        mixed
    );
}

#[test]
fn a_default_namespace_inside_a_value_becomes_a_prefix_and_none_stays_none() {
    let [value] = <[Property; 1]>::try_from(set(
        r#"<t:v xmlns:t="urn:t"><foo xmlns="http://bar"><baz/></foo><plain xmlns=""/></t:v>"#,
    ))
    .expect("one");
    assert_eq!(
        value.as_xml(),
        r#"<p0:v xmlns:p0="urn:t" xmlns:p1="http://bar"><p1:foo><p1:baz/></p1:foo><plain/></p0:v>"#
    );
    let [nullns] = <[Property; 1]>::try_from(set(r#"<nullns xmlns="">x</nullns>"#)).expect("one");
    assert_eq!(nullns.name().namespace(), "");
    assert_eq!(nullns.as_xml(), "<nullns>x</nullns>");
}

#[test]
fn whitespace_and_references_are_kept_where_a_reader_would_change_them() {
    let [value] = <[Property; 1]>::try_from(set(
        "<w xmlns=\"urn:w\" a=\"1&#10;2&#9;3&#13;4\" b=\"tab\tline\nend\">x&#13;y\r\nz  </w>",
    ))
    .expect("one");
    assert_eq!(
        value.as_xml(),
        "<p0:w xmlns:p0=\"urn:w\" a=\"1&#10;2&#9;3&#13;4\" b=\"tab line end\">x&#13;y\nz  </p0:w>",
        "literal tabs and line ends of an attribute are spaces, as XML reads them"
    );
    assert_eq!(value.text(), Some("x\ry\nz  "));
    assert_eq!(
        Property::from_xml(value.as_xml()).expect("reads back"),
        value
    );
}

#[test]
fn markup_in_values_is_escaped_by_the_writer() {
    let [value] = <[Property; 1]>::try_from(set(
        r#"<e xmlns="urn:e" q="&quot;'&lt;&amp;">&lt;b&gt;&amp;]]&gt;"'</e>"#,
    ))
    .expect("one");
    assert_eq!(value.text(), Some("<b>&]]>\"'"));
    assert_eq!(
        value.as_xml(),
        r#"<p0:e xmlns:p0="urn:e" q="&quot;&apos;&lt;&amp;">&lt;b&gt;&amp;]]&gt;"'</p0:e>"#
    );
}

#[test]
fn the_most_bytes_hold_for_the_stored_form() {
    let name_and_tags = r#"<p0:a xmlns:p0="urn:a"></p0:a>"#.len();
    let fits = "x".repeat(MAX_PROPERTY_BYTES - name_and_tags);
    let [stored] = <[Property; 1]>::try_from(set(&format!(r#"<y:a xmlns:y="urn:a">{fits}</y:a>"#)))
        .expect("one");
    assert_eq!(stored.as_xml().len(), MAX_PROPERTY_BYTES);
    let over = format!(r#"<p0:a xmlns:p0="urn:a">{fits}x</p0:a>"#);
    let refused = Property::from_xml(&over).expect_err("one byte over");
    assert!(
        matches!(&refused, BodyError::PropertyTooLarge(name) if name.local_name() == "a"),
        "{refused:?}"
    );
    let grows = "<".repeat(4100);
    assert!(grows.len() < MAX_PROPERTY_BYTES, "as text, it fits");
    let element = Element {
        name: PropertyName::read("urn:a".into(), "a".into()),
        attributes: Vec::new(),
        children: vec![Node::Text(grows)],
    };
    assert!(
        Property::new(element, None).is_err(),
        "measured as written, escapes and all"
    );
}

#[test]
fn a_stored_property_is_one_element_and_nothing_else() {
    for stored in ["", "text", "<a/><b/>", "<a>", "<x:a/>", "<!DOCTYPE a><a/>"] {
        assert!(Property::from_xml(stored).is_err(), "{stored:?}");
    }
    let read = Property::from_xml(r#"<a xml:lang="ko">한</a>"#).expect("reads");
    assert_eq!(read.as_xml(), r#"<a xml:lang="ko">한</a>"#);
}

use std::fmt::Write as _;

use super::*;
use crate::xml::{Precondition, Propfind, Status};

/// Reads every item of `body` and counts them.
fn walk(body: &str) -> Result<usize, BodyError> {
    let mut reader = Reader::new(body.as_bytes())?;
    let mut items = 0;
    loop {
        match reader.next()? {
            Item::Eof => return Ok(items),
            Item::Start(_) | Item::End | Item::Text(_) => items += 1,
        }
    }
}

const BILLION_LAUGHS: &str = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [
 <!ENTITY lol "lol">
 <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
 <!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">
 <!ENTITY lol4 "&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;&lol3;">
 <!ENTITY lol9 "&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;&lol4;">
]>
<D:propfind xmlns:D="DAV:"><D:prop><x xmlns="urn:x">&lol9;</x></D:prop></D:propfind>"#;

const EXTERNAL_ENTITY: &str = r#"<?xml version="1.0"?>
<!DOCTYPE propfind [<!ENTITY secret SYSTEM "file:///etc/passwd">]>
<D:propfind xmlns:D="DAV:"><D:prop><x xmlns="urn:x">&secret;</x></D:prop></D:propfind>"#;

#[test]
fn a_billion_laughs_is_refused_at_its_document_type() {
    let refused = Propfind::parse(BILLION_LAUGHS.as_bytes());
    assert!(
        matches!(refused, Err(BodyError::DocumentType)),
        "{refused:?}"
    );
}

#[test]
fn an_external_entity_is_refused_with_no_external_entities() {
    let refused = Propfind::parse(EXTERNAL_ENTITY.as_bytes()).expect_err("a document type");
    assert!(matches!(refused, BodyError::DocumentType), "{refused:?}");
    assert_eq!(refused.status(), Status::Forbidden);
    assert_eq!(
        refused.precondition(),
        Some(Precondition::NoExternalEntities)
    );
    let late = r#"<a/><!DOCTYPE a SYSTEM "http://example.com/a.dtd">"#;
    assert!(matches!(walk(late), Err(BodyError::DocumentType)));
}

#[test]
fn an_entity_declared_outside_a_document_type_is_refused() {
    let body = r#"<a><!ENTITY x SYSTEM "file:///etc/passwd">&x;</a>"#;
    assert!(matches!(walk(body), Err(BodyError::Syntax(_))));
}

/// `depth` elements, one inside the other.
fn nested(depth: usize) -> String {
    format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth))
}

#[test]
fn a_body_nested_past_the_most_depth_is_refused_however_small() {
    let deepest = nested(MAX_DEPTH);
    assert_eq!(walk(&deepest).expect("as deep as allowed"), 2 * MAX_DEPTH);
    let too_deep = nested(MAX_DEPTH + 1);
    assert!(too_deep.len() < 512, "the depth is what is refused");
    assert!(matches!(walk(&too_deep), Err(BodyError::TooDeep)));
    let open_only = "<a>".repeat(10_000);
    assert!(matches!(walk(&open_only), Err(BodyError::TooDeep)));
    let empty = format!(
        "{}<a/>{}",
        "<a>".repeat(MAX_DEPTH),
        "</a>".repeat(MAX_DEPTH)
    );
    assert!(matches!(walk(&empty), Err(BodyError::TooDeep)));
}

#[test]
fn a_body_past_the_most_bytes_is_refused_before_it_is_read() {
    let head = r#"<D:propfind xmlns:D="DAV:"><D:allprop/></D:propfind>"#;
    let exactly = format!("{head}{}", " ".repeat(MAX_BODY_BYTES - head.len()));
    assert_eq!(exactly.len(), MAX_BODY_BYTES);
    assert!(Propfind::parse(exactly.as_bytes()).is_ok());
    let over = format!("{exactly} ");
    let refused = Propfind::parse(over.as_bytes()).expect_err("too large");
    assert!(matches!(refused, BodyError::TooLarge), "{refused:?}");
    assert_eq!(refused.status(), Status::PayloadTooLarge);
}

#[test]
fn what_quick_xml_lets_through_is_refused_here() {
    let cases = [
        ("<a>", "an element that is not closed"),
        ("<foo>", "an element that is not closed"),
        ("<a/><b/>", "a second root element"),
        ("text<a/>", "text outside the root element"),
        ("<a/>text", "text outside the root element"),
        ("<x:a/>", "a prefix that is not declared"),
        (
            r#"<D:propfind xmlns:D="DAV:"><D:prop><bar:foo xmlns:bar=""/></D:prop></D:propfind>"#,
            "a prefix declared to no namespace",
        ),
        ("<a xmlns:p=''/>", "a prefix declared to no namespace"),
        (
            "<a xmlns:xml='urn:x'/>",
            "a namespace declared against its rules",
        ),
        (
            "<a xmlns:xmlns='urn:x'/>",
            "a namespace declared against its rules",
        ),
        (
            "<a xmlns:p='http://www.w3.org/XML/1998/namespace'/>",
            "a namespace declared against its rules",
        ),
        (
            "<a xmlns='http://www.w3.org/2000/xmlns/'/>",
            "a namespace declared against its rules",
        ),
        ("<xmlns:a/>", "a prefix that is not declared"),
        ("<a xmlns:p:q='urn:x'/>", "a name that is not a name of XML"),
        ("<:a xmlns='urn:d'/>", "a name that is not a name of XML"),
        (
            "<a xmlns='urn:d' :b='1'/>",
            "a name that is not a name of XML",
        ),
        ("<a xmlns:='urn:d'/>", "a name that is not a name of XML"),
        (
            r#"<D:propfind xmlns:D="DAV:" xmlns="urn:x"><D:prop><:a/></D:prop></D:propfind>"#,
            "a name that is not a name of XML",
        ),
        ("&#32;<a/>", "text outside the root element"),
        ("<a/>&#32;", "text outside the root element"),
        ("&amp;<a/>", "text outside the root element"),
        ("<![CDATA[ ]]><a/>", "text outside the root element"),
        ("<a/><![CDATA[]]>", "text outside the root element"),
        ("<a><!-- \u{1} --></a>", "a character XML does not allow"),
        ("<?pi \u{fffe}?><a/>", "a character XML does not allow"),
        (
            "<?xml version='1.0' standalone='wat'?><a/>",
            "an XML declaration against its grammar",
        ),
        (
            "<?xml version='1.0' x='y'?><a/>",
            "an XML declaration against its grammar",
        ),
        (
            "<?xml encoding='UTF-8' version='1.0'?><a/>",
            "an XML declaration against its grammar",
        ),
        (
            "<?xml version='1.0' standalone='yes' encoding='UTF-8'?><a/>",
            "an XML declaration against its grammar",
        ),
        ("<?xml?><a/>", "an XML declaration against its grammar"),
        ("<a>&nope;</a>", "an entity that is not declared"),
        ("<a>&#1;</a>", "a character XML does not allow"),
        ("<a>\u{1}</a>", "a character XML does not allow"),
        ("<a b='&#xFFFE;'/>", "a character XML does not allow"),
        (
            r#"<a xmlns:x="urn:u" xmlns:y="urn:u" x:b="1" y:b="2"/>"#,
            "an attribute given twice",
        ),
        ("<a b='1' b='2'/>", "an attribute given twice"),
        (
            "<a xmlns:x='urn:u' xmlns:x='urn:v'/>",
            "an attribute given twice",
        ),
        (
            "<a xmlns='urn:u' xmlns='urn:u'/>",
            "an attribute given twice",
        ),
        (
            " <?xml version=\"1.0\"?><a/>",
            "an XML declaration after the start",
        ),
        ("", "no root element"),
        ("<!-- only -->", "no root element"),
    ];
    for (body, why) in cases {
        let refused = walk(body);
        assert!(
            matches!(refused, Err(BodyError::NotWellFormed(reason)) if reason == why),
            "{body:?}: {refused:?}"
        );
    }
}

#[test]
fn what_quick_xml_refuses_is_a_syntax_error() {
    let bodies = [
        "<a></b>",
        "<a b=c/>",
        "<a><!foo></a>",
        "<",
        "<a><!--bad--comment--></a>",
        "<!-- a -- b --><a/>",
        "<a><!---></a>",
        "<a><!-- x ---></a>",
        "<?xml version='1.0' version='1.0'?><a/>",
    ];
    for body in bodies {
        let refused = walk(body);
        assert!(
            matches!(refused, Err(BodyError::Syntax(_))),
            "{body:?}: {refused:?}"
        );
    }
}

#[test]
fn only_xml_1_0_in_utf_8_is_read() {
    let latin = r#"<?xml version="1.0" encoding="ISO-8859-1"?><a/>"#;
    assert!(matches!(walk(latin), Err(BodyError::Invalid(_))));
    let newer = r#"<?xml version="1.1"?><a/>"#;
    assert!(matches!(walk(newer), Err(BodyError::Invalid(_))));
    let utf8 = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?><a>\u{10000}</a>";
    assert_eq!(walk(utf8).expect("UTF-8 with a mark"), 3);
    assert!(matches!(
        walk("<a>\u{0}</a>"),
        Err(BodyError::NotWellFormed(_))
    ));
    for bytes in [
        &b"<a>\xff</a>"[..],
        b"<a><!--\xff--></a>",
        b"<?pi \xff?><a/>",
    ] {
        let invalid = Reader::new(bytes)
            .and_then(|mut reader| (0..3).try_for_each(|_| reader.next().map(drop)));
        assert!(matches!(invalid, Err(BodyError::Syntax(_))), "{invalid:?}");
    }
    assert_eq!(
        walk("<!----><a><!-- - --></a>").expect("comments XML allows"),
        2
    );
    for declared in [
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?><a/>"#,
        "<?xml version='1.0' standalone='no'?><a/>",
        "<?xml version = '1.0'  encoding = 'UTF-8' ?><a/>",
    ] {
        assert_eq!(walk(declared).expect(declared), 2);
    }
}

#[test]
fn comments_instructions_and_data_sections_are_read_as_xml_reads_them() {
    let body = "<?xml version=\"1.0\"?><!-- c --><?pi x?><a>x<![CDATA[<&>]]>&lt;&#x41;&#66;<!-- in -->y</a><!-- after -->";
    let mut reader = Reader::new(body.as_bytes()).expect("small");
    let root = reader.root().expect("a root");
    let element = reader.element(root).expect("an element");
    reader.finish().expect("nothing after");
    assert_eq!(element.children, [Node::Text("x<&><ABy".to_owned())]);
}

#[test]
fn a_binding_ends_with_the_element_that_made_it() {
    let body = "<p:a xmlns:p='urn:x' xmlns:xml='http://www.w3.org/XML/1998/namespace'>\
        <p:b xmlns:p='urn:y' xmlns='urn:d'><c/><e xmlns=''/></p:b><p:f/><g/></p:a>";
    let mut reader = Reader::new(body.as_bytes()).expect("small");
    let root = reader.root().expect("a root");
    let element = reader.element(root).expect("an element");
    reader.finish().expect("nothing after");
    let mut names = Vec::new();
    let mut stack = vec![&element];
    while let Some(element) = stack.pop() {
        names.push(element.name.to_string());
        for child in element.children.iter().rev() {
            if let Node::Element(child) = child {
                stack.push(child);
            }
        }
    }
    assert_eq!(
        names,
        ["{urn:x}a", "{urn:y}b", "{urn:d}c", "{}e", "{urn:x}f", "{}g"]
    );
}

#[test]
fn names_are_namespace_exact_and_xml_lang_is_inherited() {
    let body = r#"<r xml:lang="ko" xmlns="urn:default" xmlns:p="urn:p"><p:a p:x="1" y="2"><b xmlns="" xml:lang="en"/><c/></p:a></r>"#;
    let mut reader = Reader::new(body.as_bytes()).expect("small");
    let root = reader.root().expect("a root");
    assert_eq!(
        root.name,
        PropertyName::read("urn:default".into(), "r".into())
    );
    assert_eq!(root.inherited_lang, None);
    let a = reader.child().expect("read").expect("a child");
    assert_eq!(a.name, PropertyName::read("urn:p".into(), "a".into()));
    assert_eq!(a.inherited_lang.as_deref(), Some("ko"));
    let attributes: Vec<(&str, &str, &str)> = a
        .attributes
        .iter()
        .map(|attribute| {
            let name = &attribute.name;
            (name.namespace(), name.local_name(), &*attribute.value)
        })
        .collect();
    assert_eq!(attributes, [("urn:p", "x", "1"), ("", "y", "2")]);
    let b = reader.child().expect("read").expect("b");
    assert_eq!(b.name, PropertyName::read("".into(), "b".into()));
    reader.skip().expect("b is empty");
    let c = reader.child().expect("read").expect("c");
    assert_eq!(c.name.namespace(), "urn:default");
    assert_eq!(
        c.inherited_lang.as_deref(),
        Some("ko"),
        "b's language ends with b"
    );
}

#[test]
fn thousands_of_attributes_are_read_once_each() {
    let mut body = String::from("<a");
    let mut count = 0;
    while body.len() < MAX_BODY_BYTES - 32 {
        write!(body, " b{count}=''").expect("writing into a String");
        count += 1;
    }
    let last = format!("{body} b0='again'/>");
    body.push_str("/>");
    let mut reader = Reader::new(body.as_bytes()).expect("as large as allowed");
    let root = reader.root().expect("one element");
    assert_eq!(root.attributes.len(), count);
    let refused = walk(&last);
    assert!(
        matches!(
            refused,
            Err(BodyError::NotWellFormed("an attribute given twice"))
        ),
        "{refused:?}"
    );
}

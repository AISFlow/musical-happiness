//! Every request body that reads is written back and read again to the same value:
//! the bodies of the tests and of `litmus`'s kinds, and property values made at random.

use super::written;
use super::*;
use crate::xml::name::XML;
use crate::xml::value::{Attribute, Node};

/// Bodies of `PROPPATCH` as `litmus`'s `props` group sends them, and odd ones.
const UPDATES: [&str; 6] = [
    r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><t:p xmlns:t="http://example.com/neon/litmus/">value0</t:p><t:q xmlns:t="http://example.com/alpha/">value1</t:q></D:prop></D:set></D:propertyupdate>"#,
    r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><t:valnspace xmlns:t="http://example.com/neon/litmus/"><foo xmlns="http://bar"/></t:valnspace></D:prop></D:set><D:remove><D:prop><t:gone xmlns:t="urn:t"/></D:prop></D:remove></D:propertyupdate>"#,
    "<D:propertyupdate xmlns:D=\"DAV:\"><D:set><D:prop><h xmlns=\"urn:h\">\u{10000} 한글 &amp; &lt;tag&gt; ]]&gt;</h><nullns xmlns=\"\">x</nullns></D:prop></D:set></D:propertyupdate>",
    r#"<D:propertyupdate xmlns:D="DAV:" xml:lang="ko"><D:set><D:prop><w xmlns="urn:w"><foo>bar</foo> mixed <z:b xmlns:z="urn:z" z:at="1&#10;2&#9;3" plain="a&#13;b">x</z:b></w></D:prop></D:set></D:propertyupdate>"#,
    "<D:propertyupdate xmlns:D=\"DAV:\"><D:set><D:prop><cr xmlns=\"urn:cr\">a&#13;b\r\nc\rd</cr><e xmlns=\"urn:cr\"></e><s xmlns=\"urn:cr\">  </s></D:prop></D:set></D:propertyupdate>",
    r#"<a:propertyupdate xmlns:a="DAV:" xmlns:b="urn:b"><a:set><a:prop><b:x b:y="1" xml:space="preserve"><b:y/><a:href>/a</a:href></b:x></a:prop></a:set></a:propertyupdate>"#,
];

#[test]
fn proppatch_bodies_read_back_the_same_from_what_is_written() {
    for body in UPDATES {
        let read = PropertyUpdate::parse(body.as_bytes()).expect("reads");
        let written = written::update(&read);
        let again = PropertyUpdate::parse(&written).expect("reads back");
        assert_eq!(again, read, "{body}\n{}", String::from_utf8_lossy(&written));
        assert_eq!(written::update(&again), written, "written the same twice");
    }
}

#[test]
fn propfind_lock_and_mkcol_bodies_read_back_the_same() {
    let propfinds = [
        &b""[..],
        b"<D:propfind xmlns:D='DAV:'><D:propname/></D:propfind>",
        b"<propfind xmlns='DAV:'><allprop/><include><x xmlns='urn:x'/><getetag/></include></propfind>",
        b"<D:propfind xmlns:D='DAV:'><D:prop><D:getetag/><n xmlns=''/><q:a xmlns:q='urn:q'/></D:prop></D:propfind>",
    ];
    for body in propfinds {
        let read = Propfind::parse(body).expect("reads");
        let written = written::propfind(&read);
        let again = Propfind::parse(&written).expect("reads back");
        assert_eq!(again, read);
        assert_eq!(written::propfind(&again), written, "written the same twice");
    }
    let locks = [
        "<D:lockinfo xmlns:D='DAV:'><D:lockscope><D:shared/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>",
        "<D:lockinfo xmlns:D='DAV:' xml:lang='en'><D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope><D:owner>litmus test suite <D:href>http://x/</D:href></D:owner></D:lockinfo>",
    ];
    for body in locks {
        let LockRequest::New(info) = LockRequest::parse(body.as_bytes()).expect("reads") else {
            panic!("a new lock: {body}");
        };
        let written = written::lockinfo(&info);
        let LockRequest::New(again) = LockRequest::parse(&written).expect("reads back") else {
            panic!("a new lock again: {body}");
        };
        assert_eq!(again, info);
        assert_eq!(written::lockinfo(&again), written, "written the same twice");
    }
    let mkcols = [
        SPECIAL_RESOURCE,
        "<D:mkcol xmlns:D='DAV:'><D:set><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:set><D:set><D:prop><x xmlns='urn:x'>1</x></D:prop></D:set></D:mkcol>",
    ];
    for body in mkcols {
        let read = Mkcol::parse(body.as_bytes()).expect("reads");
        let written = written::mkcol(&read);
        let again = Mkcol::parse(&written).expect("reads back");
        assert_eq!(again, read);
        assert_eq!(written::mkcol(&again), written, "written the same twice");
    }
}

/// The `SplitMix64` generator.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("a usize fits in u64");
        usize::try_from(self.next() % bound).expect("below a usize")
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

fn random_name(random: &mut Random) -> PropertyName {
    let namespace = random.pick(&["", "DAV:", "urn:a", "http://example.com/b?c=1&d", "urn:한"]);
    let local = random.pick(&["a", "x-y", "z.1", "_u", "한글", "href"]);
    name(namespace, local)
}

fn random_text(random: &mut Random) -> String {
    let pieces = [
        "a",
        " ",
        "\t",
        "\n",
        "\r",
        "\r\n",
        "<",
        "&",
        ">",
        "]]>",
        "\"",
        "'",
        "\u{10000}",
        "é",
    ];
    (0..=random.below(6))
        .map(|_| random.pick(&pieces))
        .collect()
}

/// An element at random, `depth` levels at most below it.
fn random_element(random: &mut Random, depth: usize) -> Element {
    let mut attributes: Vec<Attribute> = Vec::new();
    for _ in 0..random.below(3) {
        let name = if random.below(4) == 0 {
            name(XML, "lang")
        } else {
            random_name(random)
        };
        if attributes.iter().all(|attribute| attribute.name != name) {
            let value = random_text(random);
            attributes.push(Attribute {
                name,
                value: value.into(),
            });
        }
    }
    let mut children: Vec<Node> = Vec::new();
    for _ in 0..random.below(4) {
        if depth > 0 && random.below(2) == 0 {
            children.push(Node::Element(random_element(random, depth - 1)));
        } else if !matches!(children.last(), Some(Node::Text(_))) {
            children.push(Node::Text(random_text(random)));
        }
    }
    Element {
        name: random_name(random),
        attributes,
        children,
    }
}

#[test]
fn property_values_made_at_random_read_back_as_made() {
    for seed in 0..3_000 {
        let mut random = Random(seed);
        let mut changes = Vec::new();
        for _ in 0..=random.below(3) {
            let element = random_element(&mut random, 4);
            let property = Property::new(element, None).expect("small");
            changes.push(PropertyChange::Set(property));
            if random.below(3) == 0 {
                changes.push(PropertyChange::Remove(random_name(&mut random)));
            }
        }
        let made = PropertyUpdate { changes };
        let body = written::update(&made);
        let shown = String::from_utf8_lossy(&body);
        let read = PropertyUpdate::parse(&body)
            .unwrap_or_else(|error| panic!("seed {seed}: {error}: {shown}"));
        assert_eq!(read, made, "seed {seed}: {shown}");
        for change in made.changes() {
            if let PropertyChange::Set(property) = change {
                let stored = Property::from_xml(property.as_xml()).expect("reads back");
                assert_eq!(&stored, property, "seed {seed}");
            }
        }
    }
}

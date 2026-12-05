use super::*;

fn parse(value: &str) -> Result<IfHeader, HeaderError> {
    IfHeader::try_from(value.as_bytes())
}

fn token(id: &str) -> LockToken {
    LockToken::from_id(id).expect("an id")
}

const A: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
const B: &str = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5c";

fn tag(opaque: &str) -> EntityTag {
    EntityTag::parsed(Strength::Strong, opaque.to_owned())
}

#[test]
fn the_no_tag_example_of_10_4_6_holds_for_either_list() {
    let folded = parse(&format!(
        "(<urn:uuid:{A}>\r\n\t [\"I am an ETag\"])\t([\"I am another ETag\"])"
    ));
    assert_eq!(
        folded.expect_err("a header of HTTP holds no CR or LF"),
        HeaderError::Malformed(Header::If)
    );
    let header = parse(&format!(
        "(<urn:uuid:{A}> [\"I am an ETag\"]) ([\"I am another ETag\"])"
    ))
    .expect("the example reads");
    let locks = [token(A)];
    let first = tag("I am an ETag");
    let second = tag("I am another ETag");
    let state = |etag, locks| move |_: Option<&ResourceTag>| ResourceState { etag, locks };
    assert!(header.evaluate(state(Some(&first), &locks)));
    assert!(!header.evaluate(state(Some(&first), &[])));
    assert!(header.evaluate(state(Some(&second), &[])));
    assert!(!header.evaluate(state(None, &locks)));
    assert_eq!(header.submitted().collect::<Vec<_>>(), [&token(A)]);
    assert_eq!(header.resources(), Vec::<&ResourceTag>::new());
}

#[test]
fn not_reverses_one_condition_of_10_4_7() {
    let header = parse(&format!("(Not <urn:uuid:{A}> <urn:uuid:{B}>)")).expect("the example reads");
    let only_b = [token(B)];
    let both = [token(A), token(B)];
    let state = |locks| move |_: Option<&ResourceTag>| ResourceState { etag: None, locks };
    assert!(header.evaluate(state(&only_b)));
    assert!(!header.evaluate(state(&both)));
    assert!(!header.evaluate(state(&[])));
    assert_eq!(
        header.submitted().cloned().collect::<Vec<_>>(),
        [token(A), token(B)],
        "a token under Not is submitted too"
    );
}

#[test]
fn not_dav_no_lock_always_holds_and_submits_the_token_of_10_4_8() {
    let header = parse(&format!("(<urn:uuid:{A}>) (Not <DAV:no-lock>)")).expect("reads");
    assert!(header.evaluate(|_| ResourceState::default()));
    assert_eq!(header.submitted().cloned().collect::<Vec<_>>(), [token(A)]);
    let header = parse("(<DAV:no-lock>)").expect("reads");
    assert!(!header.evaluate(|_| ResourceState::default()));
}

#[test]
fn tagged_lists_apply_to_their_resource_as_in_10_4_9_and_10_4_10() {
    let header = parse(&format!(
        "</resource1> (<urn:uuid:{A}> [W/\"A weak ETag\"]) ([\"strong ETag\"])"
    ))
    .expect("the example reads");
    let resources = header.resources();
    assert_eq!(resources.len(), 1);
    assert_eq!(resources[0].as_str(), "/resource1");
    let weak_match = tag("A weak ETag");
    let locks = [token(A)];
    assert!(header.evaluate(|resource| {
        assert_eq!(resource.map(ResourceTag::as_str), Some("/resource1"));
        ResourceState {
            etag: Some(&weak_match),
            locks: &locks,
        }
    }));
    let header = parse(&format!("<http://www.example.com/specs/> (<urn:uuid:{A}>)"))
        .expect("the example reads");
    assert_eq!(
        header.resources()[0].as_str(),
        "http://www.example.com/specs/"
    );
}

#[test]
fn an_unmapped_url_has_no_tag_and_no_lock_as_in_10_4_11() {
    let unmapped = |_: Option<&ResourceTag>| ResourceState::default();
    assert!(
        !parse("</specs/rfc2518.doc> ([\"4217\"])")
            .expect("reads")
            .evaluate(unmapped)
    );
    assert!(
        parse("</specs/rfc2518.doc> (Not [\"4217\"])")
            .expect("reads")
            .evaluate(unmapped)
    );
}

#[test]
fn every_list_of_a_tagged_header_belongs_to_the_tag_before_it() {
    let header = parse(&format!(
        "</a> ([\"1\"]) </b> (<urn:uuid:{A}>) ([\"2\"]) </a> ([\"3\"])"
    ))
    .expect("reads");
    let tags: Vec<&str> = header
        .resources()
        .into_iter()
        .map(ResourceTag::as_str)
        .collect();
    assert_eq!(tags, ["/a", "/b"]);
    let b_tag = tag("2");
    let b_only = |resource: Option<&ResourceTag>| match resource.map(ResourceTag::as_str) {
        Some("/b") => ResourceState {
            etag: Some(&b_tag),
            locks: &[],
        },
        _ => ResourceState::default(),
    };
    assert!(header.evaluate(b_only), "the third list is /b's");
}

#[test]
fn what_the_grammar_refuses_is_malformed() {
    let cases = [
        "",
        "   ",
        "()",
        "(",
        "</a>",
        "</a> </b> ([\"1\"])",
        "([\"1\"]) </a> ([\"2\"])",
        "</a> ([\"1\"]) ([\"2\"]",
        "(Not)",
        "(Not [\"1\"] Not)",
        "(Nothing [\"1\"])",
        "(Not Not [\"1\"])",
        "(< urn:x>)",
        "(<urn:a b>)",
        "(<no-scheme>)",
        "([ \"1\"])",
        "([\"1\" ])",
        "([\"1\"",
        "([1])",
        "([w/\"1\"])",
        "([\"a\u{1}b\"])",
        "([\"a\\\rb\"])",
        "([\"a\\\nb\"])",
        "([\"a\\\u{0}b\"])",
        "([\"a\\\u{7f}b\"])",
        "<//host/a> ([\"1\"])",
        "<a> ([\"1\"])",
        "([\"1\"]) x",
        "([\"1\"]),([\"2\"])",
    ];
    for case in cases {
        assert_eq!(
            parse(case),
            Err(HeaderError::Malformed(Header::If)),
            "{case:?}"
        );
    }
}

#[test]
fn a_tag_is_kept_once_for_every_list_after_it() {
    let tag = format!("/{}", "a".repeat(6_000));
    let header = parse(&format!("<{tag}>{}", "([\"x\"])".repeat(256))).expect("reads");
    assert_eq!(header.lists.len(), 256);
    let first = header.lists[0].resource.as_ref().expect("tagged").as_str();
    assert_eq!(first, tag);
    assert!((header.lists.iter()).all(|list| {
        list.resource
            .as_ref()
            .is_some_and(|resource| std::ptr::eq(resource.as_str(), first))
    }));
}

#[test]
fn not_is_read_in_any_case_and_quoted_pairs_unquote() {
    let header = parse("(nOt[\"a\\\"b\"])").expect("reads");
    let quoted = tag("a\"b");
    assert!(!header.evaluate(|_| ResourceState {
        etag: Some(&quoted),
        locks: &[],
    }));
    let latin = parse("([\"caf\u{e9}\"])").expect("UTF-8 bytes read as ISO-8859-1");
    let (utf8, read) = (tag("caf\u{e9}"), tag("caf\u{c3}\u{a9}"));
    let with = |etag| move |_: Option<&ResourceTag>| ResourceState { etag, locks: &[] };
    assert!(!latin.evaluate(with(Some(&utf8))));
    assert!(latin.evaluate(with(Some(&read))));
}

#[test]
fn a_header_past_the_most_conditions_is_refused() {
    let at_most = format!("({})", "[\"x\"] ".repeat(MAX_CONDITIONS));
    assert!(parse(&at_most).is_ok());
    let past = format!("({})", "[\"x\"] ".repeat(MAX_CONDITIONS + 1));
    assert_eq!(parse(&past), Err(HeaderError::TooManyConditions));
}

mod random;

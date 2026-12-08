//! The most memory a body takes to read or to answer, counted by the allocator of this
//! test binary on the thread that does it: bodies whose few bytes could be multiplied.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use super::write::Xml;
use crate::xml::{
    BodyError, MAX_BODY_BYTES, MAX_HELD_BYTES, MAX_LOCK_RESPONSE_BYTES, MAX_MULTISTATUS_BYTES,
    MAX_PROPERTY_BYTES, MAX_RESPONSE_BYTES, MAX_SHARED_LOCKS, Status,
};
use crate::{
    ActiveLock, Depth, EntityTag, Href, LiveProperty, LockScope, LockToken, MultiStatus,
    MultiStatusTooLarge, Prop, PropResult, Property, PropertyName, PropertyUpdate, Propfind,
    ResourceKind, ResponseTooLarge, encode_properties_response, lock_response, mkcol_response,
};

thread_local! {
    static NOW: Cell<usize> = const { Cell::new(0) };
    static MOST: Cell<usize> = const { Cell::new(0) };
}

/// The system's allocator, counting what each thread holds and the most it held.
struct Counting;

// SAFETY: every call is handed on to the system's allocator with the arguments it was
// given; the counters are constant-initialized thread locals without a destructor,
// which allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        NOW.with(|now| {
            let held = now.get() + layout.size();
            now.set(held);
            MOST.with(|most| most.set(most.get().max(held)));
        });
        // SAFETY: the caller keeps the contract of `alloc` for this layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        NOW.with(|now| now.set(now.get().saturating_sub(layout.size())));
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The most this thread holds while `run` runs, above what it held before.
fn most_during<T>(run: impl FnOnce() -> T) -> (usize, T) {
    let before = NOW.with(Cell::get);
    MOST.with(|most| most.set(before));
    let outcome = run();
    (MOST.with(Cell::get).saturating_sub(before), outcome)
}

/// A namespace URI of `length` bytes.
fn uri(length: usize) -> String {
    format!("urn:{}", "u".repeat(length - 4))
}

/// Codex's body: one 60,000-byte namespace and `children` names in it.
fn long_namespace(children: usize) -> String {
    format!(
        r#"<D:propfind xmlns:D="DAV:" xmlns:p="{}"><D:prop>{}</D:prop></D:propfind>"#,
        uri(60_000),
        "<p:x/>".repeat(children)
    )
}

/// A shape of body: its name, and the body with a number of elements.
type Shape = (&'static str, fn(usize) -> String);

/// The shapes whose few bytes a reader could multiply.
fn shapes() -> [Shape; 5] {
    [
        ("60 KB prefix x children", long_namespace),
        ("60 KB default namespace x children", |children| {
            format!(
                r#"<D:propfind xmlns:D="DAV:"><D:prop xmlns="{}">{}</D:prop></D:propfind>"#,
                uri(60_000),
                "<x/>".repeat(children)
            )
        }),
        ("15 KB prefix x attributes in one value", |children| {
            format!(
                r#"<D:propertyupdate xmlns:D="DAV:" xmlns:p="{}"><D:set><D:prop><v>{}</v></D:prop></D:set></D:propertyupdate>"#,
                uri(15_000),
                "<x p:a=''/>".repeat(children)
            )
        }),
        ("15 KB prefix x dead properties", |children| {
            format!(
                r#"<D:propertyupdate xmlns:D="DAV:" xmlns:p="{}"><D:set><D:prop>{}</D:prop></D:set></D:propertyupdate>"#,
                uri(15_000),
                "<p:x/>".repeat(children)
            )
        }),
        ("15 KB xml:lang x dead properties", |children| {
            format!(
                r#"<D:propertyupdate xmlns:D="DAV:" xml:lang="{}"><D:set><D:prop>{}</D:prop></D:set></D:propertyupdate>"#,
                "l".repeat(15_000),
                "<x/>".repeat(children)
            )
        }),
    ]
}

/// Parses `body` as its method would: the number of names or changes it holds.
fn parse(body: &str) -> Result<usize, BodyError> {
    if body.contains("propertyupdate") {
        PropertyUpdate::parse(body.as_bytes()).map(|update| update.changes().len())
    } else {
        match Propfind::parse(body.as_bytes())? {
            Propfind::Prop(names) => Ok(names.len()),
            Propfind::AllProp { .. } | Propfind::PropName => Ok(0),
        }
    }
}

/// The most any body may make a parse take: what the budget lets it hold, and room
/// for what growing vectors keep for a moment.
const BOUND: usize = 2 * MAX_HELD_BYTES;

#[test]
fn one_long_namespace_is_shared_by_every_name_it_binds() {
    let body = long_namespace(10_000);
    assert!(body.len() <= MAX_BODY_BYTES);
    let (most, read) = most_during(|| Propfind::parse(body.as_bytes()));
    let Propfind::Prop(names) = read.expect("within the budget") else {
        panic!("a prop");
    };
    assert_eq!(names.len(), 10_000);
    let uri = uri(60_000);
    let shared = names[0].namespace();
    assert_eq!(shared, uri);
    assert!(
        (names.iter())
            .all(|name| std::ptr::eq(name.namespace(), shared) && name.local_name() == "x"),
        "every name holds the one URI its declaration made"
    );
    assert!(most < BOUND, "{most} bytes");
}

#[test]
fn what_a_body_makes_is_bounded_however_many_names_share_its_bytes() {
    for (name, shape) in shapes() {
        for children in [1_000, 5_000, 10_000] {
            let body = shape(children);
            assert!(body.len() <= MAX_BODY_BYTES, "{name} with {children}");
            let (most, outcome) = most_during(|| parse(&body));
            println!(
                "| {name} | {children} | {} | {} KiB | {outcome:?} |",
                body.len(),
                most / 1024
            );
            assert!(
                matches!(outcome, Ok(_) | Err(BodyError::TooMuchToHold)),
                "{name} with {children}: {outcome:?}"
            );
            assert!(most <= BOUND, "{name} with {children}: {most} bytes");
        }
    }
}

#[test]
fn a_body_over_the_budget_is_too_large_to_take() {
    let refused = parse(&shapes()[3].1(1_000)).expect_err("15 MB of stored properties");
    assert!(matches!(refused, BodyError::TooMuchToHold), "{refused:?}");
    assert_eq!(refused.status(), Status::PayloadTooLarge);
    assert_eq!(refused.precondition(), None);
}

#[test]
fn text_split_by_references_is_counted_as_the_one_node_it_makes() {
    let value = "a&amp;".repeat(2_500);
    let props = (0..8)
        .map(|n| format!("<p{n}>{value}</p{n}>"))
        .collect::<Vec<_>>()
        .concat();
    let body = format!(
        r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop>{props}</D:prop></D:set></D:propertyupdate>"#
    );
    assert!(body.len() <= MAX_BODY_BYTES);
    let (most, read) = most_during(|| parse(&body));
    assert_eq!(read.expect("eight values of 15 KB, as stored"), 8);
    assert!(most <= BOUND, "{most} bytes");
}

/// Codex's `PROPFIND` of the writer: one 60,000-byte namespace and `count` names in it,
/// each different.
fn distinct_names(count: usize) -> String {
    let props = (0..count)
        .map(|n| format!("<p:x{n}/>"))
        .collect::<Vec<_>>()
        .concat();
    format!(
        r#"<D:propfind xmlns:D="DAV:" xmlns:p="{}"><D:prop>{props}</D:prop></D:propfind>"#,
        uri(60_000)
    )
}

/// The names a `PROPFIND` asks for.
fn asked(body: &str) -> Vec<PropertyName> {
    match Propfind::parse(body.as_bytes()).expect("within the bounds of a body") {
        Propfind::Prop(names) => names,
        Propfind::AllProp { .. } | Propfind::PropName => panic!("a prop"),
    }
}

/// Each of `names` not found.
fn missing(names: &[PropertyName]) -> Vec<PropResult<'_>> {
    (names.iter())
        .map(|name| PropResult {
            prop: Prop::Name(name),
            status: Status::NotFound,
            error: None,
        })
        .collect()
}

#[test]
fn the_names_an_answer_gives_back_declare_their_namespace_once() {
    let href = Href::resource(["f"]).expect("a name");
    let long = uri(60_000);
    let mut written = Vec::new();
    for count in [1_000, 2_500, 5_000] {
        let body = distinct_names(count);
        assert!(body.len() <= MAX_BODY_BYTES);
        let names = asked(&body);
        let results = missing(&names);
        let (most, answer) = most_during(|| {
            let mut multistatus = MultiStatus::new();
            (multistatus.properties(&href, &results)).and_then(|()| multistatus.finish())
        });
        let answer = String::from_utf8(answer.expect("within the bound")).expect("UTF-8");
        println!(
            "| {count} names | {} bytes | {} KiB most |",
            answer.len(),
            most / 1024
        );
        assert_eq!(answer.matches(&long).count(), 1);
        assert!(
            most <= 8 * body.len(),
            "{most} bytes to answer {}",
            body.len()
        );
        let mkcol = String::from_utf8(mkcol_response(&results)).expect("UTF-8");
        assert_eq!(mkcol.matches(&long).count(), 1);
        written.push((count, answer.len()));
    }
    let [(fewest, shortest), _, (most_names, longest)] = written[..] else {
        panic!("three answers");
    };
    let per_name = (longest - shortest) / (most_names - fewest);
    assert!(per_name < 32, "{per_name} bytes a name");
}

#[test]
fn an_answer_stops_at_its_bound() {
    let names = asked(&distinct_names(5_000));
    let results = missing(&names);
    let href = Href::resource(["f"]).expect("a name");
    let (most, stopped) = most_during(|| {
        let mut multistatus = MultiStatus::new();
        (1..=1_000).find_map(|responses| {
            (multistatus.properties(&href, &results))
                .err()
                .map(|error| (responses, error))
        })
    });
    let (responses, error) = stopped.expect("stopped before a thousand responses");
    println!(
        "| stopped at response {responses} | {} KiB most |",
        most / 1024
    );
    assert_eq!(error.status(), Status::InsufficientStorage);
    assert!(responses > 1);
    assert!(most <= 2 * MAX_MULTISTATUS_BYTES, "{most} bytes");
}

#[test]
fn one_response_stops_at_the_bound_as_it_is_written() {
    let value = "v".repeat(MAX_PROPERTY_BYTES - "<x></x>".len());
    let property = Property::from_xml(&format!("<x>{value}</x>")).expect("16 KiB");
    assert_eq!(property.as_xml().len(), MAX_PROPERTY_BYTES);
    let body = format!(
        r#"<D:propfind xmlns:D="DAV:"><D:prop>{}</D:prop></D:propfind>"#,
        "<x/>".repeat(10_000)
    );
    assert!(body.len() <= MAX_BODY_BYTES);
    let names = asked(&body);
    assert!(names.iter().all(|name| name == property.name()));
    let found: Vec<PropResult<'_>> = (names.iter())
        .map(|_| PropResult {
            prop: Prop::Dead(&property),
            status: Status::Ok,
            error: None,
        })
        .collect();
    let href = Href::resource(["f"]).expect("a name");
    let (most, (written, finished)) = most_during(|| {
        let mut multistatus = MultiStatus::new();
        let written = multistatus.properties(&href, &found);
        (written, multistatus.finish())
    });
    println!(
        "| {} bytes of PROPFIND, 10,000 x 16 KiB | {written:?} | {finished:?} | {} KiB most |",
        body.len(),
        most / 1024
    );
    assert_eq!(written, Err(MultiStatusTooLarge));
    assert_eq!(finished, Err(MultiStatusTooLarge));
    assert!(most <= 2 * MAX_MULTISTATUS_BYTES, "{most} bytes");
}

#[test]
fn end_root_near_bound_does_not_double_capacity() {
    let declaration = r#"<?xml version="1.0" encoding="utf-8"?>"#;
    let bound = 64 * 1024;
    let mut xml = Xml::document_within(bound);
    xml.start("D:multistatus", &[("xmlns:D", "DAV:")]);
    let remaining = bound - declaration.len() - r#"<D:multistatus xmlns:D="DAV:">"#.len();
    // Fill to within 4 bytes of the bound so closing tag crosses `bound`.
    xml.text(&"a".repeat(remaining - 4));
    assert!(!xml.is_full());
    xml.end_root("D:multistatus");
    assert!(!xml.is_full());
    let bytes = xml.into_bytes();
    assert!(bytes.ends_with(b"</D:multistatus>"));
    // Without exact reservation, capacity would double to ~128 KiB.
    assert!(
        bytes.capacity() <= bound + 1024,
        "capacity {} doubled past bound {bound}",
        bytes.capacity()
    );
}

#[test]
fn streaming_100k_responses_holds_constant_memory() {
    let etag = EntityTag::strong("etag-1").expect("etag");
    let (most, total_bytes) = most_during(|| {
        let mut total = 0_usize;
        for i in 0..100_000_u32 {
            let name = format!("file-{i:06}.pdf");
            let href = Href::resource(["dav", "personal", &name]).expect("href");
            let results = [
                PropResult {
                    prop: Prop::Live(LiveProperty::DisplayName(&name)),
                    status: Status::Ok,
                    error: None,
                },
                PropResult {
                    prop: Prop::Live(LiveProperty::GetContentLength(4096)),
                    status: Status::Ok,
                    error: None,
                },
                PropResult {
                    prop: Prop::Live(LiveProperty::GetEtag(&etag)),
                    status: Status::Ok,
                    error: None,
                },
                PropResult {
                    prop: Prop::Live(LiveProperty::GetContentType("application/pdf")),
                    status: Status::Ok,
                    error: None,
                },
                PropResult {
                    prop: Prop::Live(LiveProperty::SupportedLock),
                    status: Status::Ok,
                    error: None,
                },
                PropResult {
                    prop: Prop::Live(LiveProperty::ResourceType(ResourceKind::Resource)),
                    status: Status::Ok,
                    error: None,
                },
            ];
            let chunk = encode_properties_response(&href, &results).expect("fits per response");
            total += chunk.len();
        }
        total
    });
    assert!(
        total_bytes > MAX_MULTISTATUS_BYTES,
        "100k entries ({total_bytes} B) must exceed the old 32 MiB in-memory cap"
    );
    assert!(
        most < 256 * 1024,
        "streaming 100k entries must stay O(1) memory, peaked at {most} bytes"
    );
}

#[test]
fn single_streamed_response_enforces_per_response_bound() {
    let value = "v".repeat(MAX_PROPERTY_BYTES - "<x></x>".len());
    let property = Property::from_xml(&format!("<x>{value}</x>")).expect("16 KiB");
    let found: Vec<PropResult<'_>> = (0..200)
        .map(|_| PropResult {
            prop: Prop::Dead(&property),
            status: Status::Ok,
            error: None,
        })
        .collect();
    let href = Href::resource(["f"]).expect("href");
    let (most, result) = most_during(|| encode_properties_response(&href, &found));
    assert_eq!(result, Err(ResponseTooLarge));
    assert!(
        most <= 2 * MAX_RESPONSE_BYTES,
        "single response peaked at {most} bytes"
    );
}

#[test]
fn lock_response_with_max_shared_locks_and_max_owners_stays_bounded() {
    let owner_body =
        "o".repeat(MAX_PROPERTY_BYTES - r#"<p0:owner xmlns:p0="DAV:"></p0:owner>"#.len());
    let owner = Property::from_xml(&format!(
        r#"<D:owner xmlns:D="DAV:">{owner_body}</D:owner>"#
    ))
    .expect("16 KiB owner");
    let token = LockToken::from_id("0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").expect("id");
    let root = Href::resource(["dav", "personal", "shared.txt"]).expect("href");
    let lock = ActiveLock {
        scope: LockScope::Shared,
        depth: Depth::Zero,
        owner: Some(&owner),
        timeout: std::time::Duration::from_secs(3600),
        token: &token,
        root: &root,
    };
    let locks = vec![lock; MAX_SHARED_LOCKS];
    let (most, bytes) = most_during(|| lock_response(&locks));
    let bytes = bytes.expect("64 locks x 16 KiB fit within MAX_LOCK_RESPONSE_BYTES");
    assert!(bytes.len() <= MAX_LOCK_RESPONSE_BYTES + "</D:prop>".len());
    assert!(
        most <= 2 * MAX_LOCK_RESPONSE_BYTES,
        "lock_response peaked at {most} bytes"
    );
}

#[test]
fn a_bound_refuses_the_write_that_would_cross_it_and_every_write_after() {
    let declaration = r#"<?xml version="1.0" encoding="utf-8"?>"#;
    let mut xml = Xml::document_within(declaration.len() + 60);
    xml.text(&"a".repeat(50));
    assert!(!xml.is_full());
    xml.text(&"b".repeat(20));
    assert!(xml.is_full());
    xml.text("c");
    let bytes = xml.into_bytes();
    assert_eq!(
        bytes,
        format!("{declaration}{}", "a".repeat(50)).into_bytes()
    );
    assert!(
        bytes.capacity() <= declaration.len() + 60,
        "{}",
        bytes.capacity()
    );
}

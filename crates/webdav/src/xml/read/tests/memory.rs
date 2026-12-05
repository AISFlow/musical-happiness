//! The most memory a parse takes, counted by the allocator of this test binary on the
//! thread that parses: bodies whose few bytes a reader could multiply.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use crate::xml::{BodyError, MAX_BODY_BYTES, MAX_HELD_BYTES, Status};
use crate::{PropertyUpdate, Propfind};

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

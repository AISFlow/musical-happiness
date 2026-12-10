//! The tests of the bound on a form's header sections: multer reads a form through it as
//! it reads it without, a section that never ends is refused once it is too long, a
//! boundary longer than RFC 2046 allows is refused unread, and the bound's own cost
//! follows the bytes and frames and not the boundary.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::Multipart;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header::EXPECT;
use axum::middleware::from_fn;
use axum::routing::post;
use futures_util::stream;
use tower::ServiceExt as _;

use super::*;

/// The boundary of the forms of the tests.
const BOUNDARY: &str = "X-FORM-BOUNDARY";

/// What a field was read as: its name, file name, content type and bytes.
type Read = (Option<String>, Option<String>, Option<String>, Vec<u8>);

/// Forms as browsers and HTTP libraries send them, and what multer must read of them.
fn forms() -> Vec<Vec<u8>> {
    let part = |headers: &str, data: &[u8]| {
        [
            format!("--{BOUNDARY}\r\n{headers}\r\n\r\n").as_bytes(),
            data,
            b"\r\n",
        ]
        .concat()
    };
    let end = format!("--{BOUNDARY}--\r\n").into_bytes();
    let name = format!("{}.pdf", "긴 파일 이름 ".repeat(40));
    vec![
        [
            part(
                &format!(
                    "Content-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
                     Content-Type: application/pdf"
                ),
                b"%PDF-1.7\r\n--X-FORM-BOUNDAR\r\n\r\n\r\n-- not a boundary\r",
            ),
            part(
                "Content-Disposition: form-data; name=\"title\"",
                "제목".as_bytes(),
            ),
            part("Content-Disposition: form-data; name=\"empty\"", b""),
            end.clone(),
        ]
        .concat(),
        // A preamble, padding after a delimiter, and an epilogue.
        [
            b"a preamble\r\n".to_vec(),
            format!("--{BOUNDARY} \t\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n")
                .into_bytes(),
            end.clone(),
            b"an epilogue".to_vec(),
        ]
        .concat(),
        end,
    ]
}

/// The body split into frames at `cuts`.
fn split(body: &[u8], cuts: &[usize]) -> Vec<Bytes> {
    let mut frames = Vec::new();
    let mut from = 0;
    for &cut in cuts.iter().chain([body.len()].iter()) {
        if cut > from {
            frames.push(Bytes::copy_from_slice(&body[from..cut]));
            from = cut;
        }
    }
    frames
}

/// A body of these frames, as a request carries it.
fn body_of(frames: Vec<Bytes>) -> BodyDataStream {
    Body::from_stream(stream::iter(frames.into_iter().map(Ok::<_, axum::Error>))).into_data_stream()
}

/// How multer reads a body.
#[derive(Debug, Clone, Copy)]
enum Reading {
    /// Through the bound, as the server's routes read a form.
    Bounded,
    /// Straight, as without it.
    Straight,
}

/// What multer reads of the frames.
async fn read(frames: Vec<Bytes>, reading: Reading) -> Result<Vec<Read>, String> {
    read_as(frames, BOUNDARY, reading).await
}

/// What multer reads of the frames of a form with `boundary`.
async fn read_as(
    frames: Vec<Bytes>,
    boundary: &str,
    reading: Reading,
) -> Result<Vec<Read>, String> {
    let body = body_of(frames);
    let mut form = match reading {
        Reading::Bounded => multer::Multipart::new(
            BoundedForm::frames(body, boundary, &HeaderMap::new()),
            boundary,
        ),
        Reading::Straight => multer::Multipart::new(body, boundary),
    };
    let mut fields = Vec::new();
    while let Some(field) = form.next_field().await.map_err(|error| error.to_string())? {
        let name = field.name().map(str::to_owned);
        let file_name = field.file_name().map(str::to_owned);
        let content_type = field.content_type().map(ToString::to_string);
        let bytes = field.bytes().await.map_err(|error| error.to_string())?;
        fields.push((name, file_name, content_type, bytes.to_vec()));
    }
    Ok(fields)
}

/// Every form is read through the bound as without it, however its frames are cut: in
/// two at every offset, and into pieces of one and of two bytes.
#[tokio::test]
async fn a_form_is_read_through_the_bound_as_without_it() {
    for form in forms() {
        let whole = read(split(&form, &[]), Reading::Straight).await;
        assert!(whole.is_ok(), "the forms of the test are forms: {whole:?}");
        let mut cuts: Vec<Vec<usize>> = (1..form.len()).map(|at| vec![at]).collect();
        cuts.push((1..form.len()).collect());
        cuts.push((1..form.len()).step_by(2).collect());
        for cut in cuts {
            let frames = split(&form, &cut);
            assert_eq!(
                read(frames, Reading::Bounded).await,
                whole,
                "cut at {cut:?}"
            );
        }
    }
}

/// The bytes the bound hands on are the form's, in its order.
#[test]
fn the_bound_hands_on_the_form_byte_for_byte() {
    for form in forms() {
        let mut framing = Framing::new(BOUNDARY);
        let mut out = VecDeque::new();
        for frame in split(&form, &(1..form.len()).collect::<Vec<_>>()) {
            framing.feed(frame, &mut out).expect("a form passes");
        }
        out.extend(framing.finish());
        let passed: Vec<u8> = out.iter().flat_map(|frame| frame.iter().copied()).collect();
        assert_eq!(passed, form, "the bytes passed on are the form's");
    }
}

/// The header section of each part reaches the parser in one frame, however the body is
/// cut: what keeps its cost linear.
#[test]
fn a_header_section_reaches_the_parser_in_one_frame() {
    for form in forms() {
        let mut framing = Framing::new(BOUNDARY);
        let mut out = VecDeque::new();
        for frame in split(&form, &(1..form.len()).collect::<Vec<_>>()) {
            framing.feed(frame, &mut out).expect("a form passes");
        }
        let mut sections = 0;
        for frame in &out {
            if let Some(at) = memmem::find(frame, HEADERS_END) {
                assert!(
                    memmem::find(&frame[..at], b"Content-Disposition").is_some(),
                    "the end of a section comes with its start: {frame:?}"
                );
                sections += 1;
            }
        }
        let expected = memmem::find_iter(&form, b"Content-Disposition").count();
        assert_eq!(sections, expected, "one frame for each section");
    }
}

/// Feeds 1 KiB frames of `filler` after `head` until the bound refuses, and returns how
/// many bytes it took.
fn fed_until_refused(head: &[u8], filler: &[u8]) -> usize {
    let mut framing = Framing::new(BOUNDARY);
    let mut out = VecDeque::new();
    let mut fed = head.len();
    framing
        .feed(Bytes::copy_from_slice(head), &mut out)
        .expect("the head passes");
    let frame = Bytes::from(filler.repeat(1024 / filler.len()));
    loop {
        fed += frame.len();
        match framing.feed(frame.clone(), &mut out) {
            Ok(()) => assert!(fed < 1024 * 1024, "never refused"),
            Err(refusal) => {
                assert_eq!(refusal, Refusal::TooLong);
                return fed;
            }
        }
    }
}

/// A header section that never ends is refused once it passes 16 KiB: in the first part,
/// after a whole part, after a delimiter that an empty line follows (multer searches
/// only after the line break that ends the delimiter's line), and so is a preamble.
#[test]
fn a_header_section_that_never_ends_is_refused_after_16_kib() {
    let opening = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a\"\r\nX-Pad: "
    );
    let after_a_part =
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n{opening}");
    let heads = [
        opening,
        after_a_part,
        format!("--{BOUNDARY}\r\n\r\nX-Pad: "),
        format!("--{BOUNDARY} \t\r\n\r\nX-Pad: "),
    ];
    for head in &heads {
        for filler in [&b"\r\nx"[..], b"a"] {
            let fed = fed_until_refused(head.as_bytes(), filler);
            assert!(
                fed <= head.len() + MAX_PART_HEADER_BYTES + 1024,
                "{head:?}: refused after {fed} bytes"
            );
        }
    }
    let fed = fed_until_refused(b"", format!("x-{BOUNDARY}").as_bytes());
    assert!(
        fed <= MAX_PART_HEADER_BYTES + 1024,
        "a preamble: {fed} bytes"
    );
}

/// A delimiter followed by something multer cannot read on from is refused as well.
#[test]
fn a_delimiter_followed_by_no_line_break_is_refused() {
    for head in [format!("--{BOUNDARY}x\r\n"), format!("--{BOUNDARY} -\r\n")] {
        let mut framing = Framing::new(BOUNDARY);
        let refused = framing.feed(Bytes::from(head.clone()), &mut VecDeque::new());
        assert_eq!(refused, Err(Refusal::Broken), "{head:?}");
    }
}

/// A body that counts the bytes it was asked for, of a header that never ends: 8 MiB in
/// 1 KiB frames.
fn unending(read: &Arc<AtomicUsize>) -> Body {
    let head = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a\"\r\nX-Pad: "
    );
    let frames = std::iter::once(Bytes::from(head)).chain(std::iter::repeat_n(
        Bytes::from("\r\nx".repeat(341)),
        8 * 1024,
    ));
    let read = Arc::clone(read);
    Body::from_stream(stream::iter(frames).map(move |frame| {
        read.fetch_add(frame.len(), Ordering::SeqCst);
        Ok::<_, axum::Error>(frame)
    }))
}

/// A route that reads a form as `uploadFile` does: field after field, and a field that
/// cannot be read is a bad request, answered at once.
fn form_route() -> Router {
    let handler = |mut form: Multipart| async move {
        loop {
            match form.next_field().await {
                Ok(Some(_)) => {}
                Ok(None) => return StatusCode::OK,
                Err(_) => return StatusCode::BAD_REQUEST,
            }
        }
    };
    Router::new()
        .route("/", post(handler))
        .layer(from_fn(bound_part_headers))
}

/// A refused form is read to its end before the answer, so that the client can read it,
/// even where the route answers as soon as a field fails, as `uploadFile` does.
#[tokio::test]
async fn a_refused_form_is_read_to_its_end_before_the_answer() {
    let read = Arc::new(AtomicUsize::new(0));
    let request = Request::post("/")
        .header(
            CONTENT_TYPE,
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(unending(&read))
        .expect("a request");
    let response = form_route().oneshot(request).await.expect("an answer");
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let whole = "\r\nx".repeat(341).len() * 8 * 1024;
    assert!(
        read.load(Ordering::SeqCst) > whole,
        "the body was read to its end: {} bytes",
        read.load(Ordering::SeqCst)
    );
}

/// A form with `boundary` of one part named `name` that holds `data`.
fn form_of(boundary: &str, name: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
            .as_bytes(),
        data,
        format!("\r\n--{boundary}--\r\n").as_bytes(),
    ]
    .concat()
}

/// A request to [`form_route`] whose form has the type `content_type` and comes as
/// `body`, with the header `Expect` where it is given (`100-continue`: the client waits to
/// send the body until it is asked).
fn form_request(content_type: &str, body: Body, expect: Option<&'static str>) -> Request {
    let mut request = Request::post("/")
        .header(CONTENT_TYPE, content_type)
        .body(body)
        .expect("a request");
    if let Some(expect) = expect {
        request
            .headers_mut()
            .insert(EXPECT, HeaderValue::from_static(expect));
    }
    request
}

/// A body of `form` that notes whether it was asked for any of it.
fn watched(form: Vec<u8>, polled: &Arc<AtomicBool>) -> Body {
    let polled = Arc::clone(polled);
    Body::from_stream(stream::once(async move {
        polled.store(true, Ordering::SeqCst);
        Ok::<_, axum::Error>(Bytes::from(form))
    }))
}

/// A boundary of 70 bytes is a form's like any other; one of 71 is refused with 400
/// before any of the body is read, and is read and thrown away only where the client
/// sends it without being asked. An empty one is refused unread as well.
#[tokio::test]
async fn a_boundary_longer_than_70_bytes_is_refused_before_the_body_is_read() {
    let longest = "b".repeat(MAX_BOUNDARY_BYTES);
    let request = form_request(
        &format!("multipart/form-data; boundary={longest}"),
        Body::from(form_of(&longest, "a", b"1")),
        None,
    );
    let response = form_route().oneshot(request).await.expect("an answer");
    assert_eq!(response.status(), StatusCode::OK, "70 bytes are a boundary");

    let too_long = "b".repeat(MAX_BOUNDARY_BYTES + 1);
    for expect in [Some("100-continue"), None] {
        let polled = Arc::new(AtomicBool::new(false));
        let body = watched(form_of(&too_long, "a", b"1"), &polled);
        let content_type = format!("multipart/form-data; boundary={too_long}");
        let response = form_route()
            .oneshot(form_request(&content_type, body, expect))
            .await
            .expect("an answer");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{expect:?}");
        assert_eq!(
            polled.load(Ordering::SeqCst),
            expect.is_none(),
            "read only to be thrown away, where it is sent unasked"
        );

        let polled = Arc::new(AtomicBool::new(false));
        let body = watched(form_of("", "a", b"1"), &polled);
        let empty = "multipart/form-data; boundary=\"\"";
        let response = form_route()
            .oneshot(form_request(empty, body, expect))
            .await
            .expect("an answer");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "an empty one");
        assert!(!polled.load(Ordering::SeqCst), "an empty one is not read");
    }
}

/// A quoted boundary is the boundary without its quotes, as axum's `Multipart` reads it:
/// a form longer than a preamble may be passes whole.
#[tokio::test]
async fn a_quoted_boundary_is_read_without_its_quotes() {
    let boundary = "a quoted: boundary";
    let data = vec![b'q'; 2 * MAX_PART_HEADER_BYTES];
    let request = form_request(
        &format!("multipart/form-data; boundary=\"{boundary}\""),
        Body::from(form_of(boundary, "a", &data)),
        None,
    );
    let response = form_route().oneshot(request).await.expect("an answer");
    assert_eq!(response.status(), StatusCode::OK);
}

/// A form whose lines end in a bare line feed is refused through the bound, as multer
/// refuses it without.
#[tokio::test]
async fn a_bare_line_feed_is_refused_as_multer_refuses_it() {
    let form =
        format!("--{BOUNDARY}\nContent-Disposition: form-data; name=\"a\"\n\n1\n--{BOUNDARY}--\n");
    let straight = read(split(form.as_bytes(), &[]), Reading::Straight).await;
    assert!(straight.is_err(), "multer refuses it: {straight:?}");
    for cut in [vec![], (1..form.len()).collect()] {
        let bounded = read(split(form.as_bytes(), &cut), Reading::Bounded).await;
        assert!(bounded.is_err(), "cut at {cut:?}: {bounded:?}");
    }
    let refused = Framing::new(BOUNDARY).feed(Bytes::from(form), &mut VecDeque::new());
    assert_eq!(refused, Err(Refusal::Broken));
}

/// What follows the closing delimiter is passed on as it came, and multer reads none of
/// it, however it is cut: a delimiter and a part in it are no part.
#[tokio::test]
async fn an_epilogue_passes_as_it_came() {
    let form = [
        form_of(BOUNDARY, "a", b"1"),
        format!(
            "an epilogue\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"b\"\r\n\r\n2\r\n--{BOUNDARY}--"
        )
        .into_bytes(),
    ]
    .concat();
    let whole = read(split(&form, &[]), Reading::Straight).await;
    assert_eq!(whole.as_ref().map(Vec::len), Ok(1), "one field: {whole:?}");
    for at in 1..form.len() {
        assert_eq!(
            read(split(&form, &[at]), Reading::Bounded).await,
            whole,
            "cut at {at}"
        );
    }
    let mut framing = Framing::new(BOUNDARY);
    let mut out = VecDeque::new();
    for frame in split(&form, &(1..form.len()).collect::<Vec<_>>()) {
        framing.feed(frame, &mut out).expect("a form passes");
    }
    out.extend(framing.finish());
    let passed: Vec<u8> = out.iter().flat_map(|frame| frame.iter().copied()).collect();
    assert_eq!(passed, form, "the epilogue is passed on");
}

/// A part of no bytes, between two others, is read as a field of no bytes, however the
/// form is cut.
#[tokio::test]
async fn a_part_of_no_bytes_is_a_field_of_no_bytes() {
    let part = |name: &str, data: &str| {
        format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{data}\r\n")
    };
    let form = format!(
        "{}{}{}--{BOUNDARY}--\r\n",
        part("a", "1"),
        part("empty", ""),
        part("b", "2")
    );
    let whole = read(split(form.as_bytes(), &[]), Reading::Straight)
        .await
        .expect("a form");
    assert_eq!(whole[1].3, Vec::<u8>::new(), "{whole:?}");
    for at in 1..form.len() {
        let bounded = read(split(form.as_bytes(), &[at]), Reading::Bounded).await;
        assert_eq!(bounded.as_ref(), Ok(&whole), "cut at {at}");
    }
}

/// A delimiter cut across two or three frames, among data that begins it again and again
/// without ending it, is found where multer finds it.
#[tokio::test]
async fn a_delimiter_cut_across_frames_is_found() {
    let data = format!(
        "x\r\n--{}\r\n-\r\n--\r\n\r\nx--{BOUNDARY}",
        &BOUNDARY[..BOUNDARY.len() - 1]
    );
    let form = form_of(BOUNDARY, "a", data.as_bytes());
    let whole = read(split(&form, &[]), Reading::Straight).await;
    assert!(whole.is_ok(), "{whole:?}");
    let delimiter = form.len() - format!("\r\n--{BOUNDARY}--\r\n").len();
    let around = delimiter.saturating_sub(data.len())..form.len();
    for first in around.clone() {
        for second in (first + 1..form.len()).step_by(3) {
            let frames = split(&form, &[first, second]);
            assert_eq!(
                read(frames, Reading::Bounded).await,
                whole,
                "cut at {first} and {second}"
            );
        }
    }
}

/// What it costs the bound to take `form` in frames of one byte: the least of three runs.
fn cost_in_bytes(form: &[u8], boundary: &str) -> Duration {
    let whole = Bytes::copy_from_slice(form);
    let frames: Vec<Bytes> = (0..whole.len()).map(|at| whole.slice(at..=at)).collect();
    (0..3)
        .map(|_| {
            let frames = frames.clone();
            let mut framing = Framing::new(boundary);
            let mut out = VecDeque::new();
            let started = Instant::now();
            for frame in frames {
                framing.feed(frame, &mut out).expect("a form passes");
                out.clear();
            }
            started.elapsed()
        })
        .min()
        .expect("three runs")
}

/// A form of a preamble and a part whose data begins the delimiter again and again.
fn costly_form(boundary: &str) -> Vec<u8> {
    let preamble = "p".repeat(MAX_PART_HEADER_BYTES / 2);
    let near = format!("\r\n--{}", &boundary[..boundary.len() / 2]);
    let data = near.repeat(16 * 1024 / near.len() + 1);
    [
        preamble.as_bytes(),
        &form_of(boundary, "a", data.as_bytes()),
    ]
    .concat()
}

/// The bound's cost per byte does not grow with the boundary: a form in frames of one
/// byte costs it about as much with a boundary of 8 KiB as with one of 70 bytes. A
/// search built for each frame, or a seam of the boundary's length copied for each, makes
/// the long one cost a hundred times as much.
#[test]
fn the_cost_of_a_frame_does_not_grow_with_the_boundary() {
    let short = "s".repeat(MAX_BOUNDARY_BYTES);
    let long = "l".repeat(8 * 1024);
    let short_cost = cost_in_bytes(&costly_form(&short), &short);
    let long_cost = cost_in_bytes(&costly_form(&long), &long);
    assert!(
        long_cost <= short_cost * 4 + Duration::from_millis(50),
        "a boundary of 8 KiB cost {long_cost:?}, one of 70 bytes {short_cost:?}"
    );
}

/// The bound passes 2 GiB of a file's data in frames of 8 KiB in seconds, whatever its
/// bytes; it measured 0.49 s in a release build and well under ten in a test build.
#[test]
fn two_gibibytes_pass_the_bound_in_seconds() {
    const FRAME: usize = 8 * 1024;
    const FRAMES: usize = 2 * 1024 * 1024 * 1024 / FRAME;
    let near = format!("\r\n--{}", &BOUNDARY[..BOUNDARY.len() - 1]);
    let frame = Bytes::from(near.repeat(FRAME / near.len() + 1)[..FRAME].to_owned());
    let mut framing = Framing::new(BOUNDARY);
    let mut out = VecDeque::new();
    let head = format!(
        "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a\"\r\n\r\n"
    );
    framing
        .feed(Bytes::from(head), &mut out)
        .expect("the head passes");
    out.clear();
    let started = Instant::now();
    let mut passed = 0;
    for _ in 0..FRAMES {
        framing
            .feed(frame.clone(), &mut out)
            .expect("the data passes");
        passed += out.drain(..).map(|piece| piece.len()).sum::<usize>();
    }
    let took = started.elapsed();
    assert_eq!(passed, FRAMES * FRAME, "every byte is passed on");
    assert!(took < Duration::from_secs(60), "2 GiB took {took:?}");
}

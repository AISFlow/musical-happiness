//! The tests of the bound on a form's header sections: multer reads a form through it as
//! it reads it without, and a section that never ends is refused once it is too long.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::Multipart;
use axum::http::StatusCode;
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
    let body = body_of(frames);
    let mut form = match reading {
        Reading::Bounded => multer::Multipart::new(BoundedForm::frames(body, BOUNDARY), BOUNDARY),
        Reading::Straight => multer::Multipart::new(body, BOUNDARY),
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

//! A bound on the header sections of a multipart form, ahead of its parser.
//!
//! multer 3.1, the parser behind axum's `Multipart`, looks for the end of a part's
//! header section by searching all of it from its first byte each time a frame of the
//! body arrives, and for the first boundary the same way. A section that never ends
//! costs the square of its length: one of 64 MiB sent in 1 KiB chunks took 25 minutes of
//! a core, and multer bounds neither. [`bound_part_headers`] puts [`BoundedForm`] in front
//! of the parser of every route that reads a form. It follows the form as multer reads
//! it, holds the preamble and each header section back until it ends, so that the
//! parser finds the end in one search, and refuses a form whose preamble or header
//! section is longer than [`MAX_PART_HEADER_BYTES`], or that multer could not read past
//! a delimiter. What it passes on is the form, byte for byte.
//!
//! Its own cost follows the bytes and the frames, and not the boundary's length: the
//! searchers for the boundary are built once for the form, and what a frame ends with of
//! a delimiter is carried to the next as a count ([`Seeker`]), not searched again. A
//! boundary is at most [`MAX_BOUNDARY_BYTES`] long, as RFC 2046 has it; a form with a
//! longer one, or an empty one, is refused before any of its body is read.

use std::collections::VecDeque;

use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::{Multipart, Request};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::middleware::Next;
use axum::response::Response;
use bytes::BytesMut;
use futures_util::future::Either;
use futures_util::{Stream, StreamExt as _};
use memchr::memmem;

use super::limits;

/// The longest preamble, and the longest header section of a part, that a form may have,
/// in bytes: from right after the delimiter that opens the part to the empty line that
/// ends its headers. A browser's or an HTTP library's header section of a file is a
/// `Content-Disposition` with a name and a file name and a `Content-Type`: well under
/// 1 KiB, with room for a long file name.
pub(crate) const MAX_PART_HEADER_BYTES: usize = 16 * 1024;

/// The longest boundary a form may have, in bytes (RFC 2046 §5.1.1): nothing else bounds
/// it before the parser, and a searcher costs as much as its pattern is long.
pub(crate) const MAX_BOUNDARY_BYTES: usize = 70;

/// What ends a header section.
const HEADERS_END: &[u8] = b"\r\n\r\n";

/// What a form is refused for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
enum Refusal {
    /// The preamble, or a header section, is longer than [`MAX_PART_HEADER_BYTES`].
    #[error("a part's headers, or the preamble, are longer than {MAX_PART_HEADER_BYTES} bytes")]
    TooLong,
    /// A delimiter is followed by neither `--` nor, after spaces and tabs, a line break.
    #[error("a boundary of the form is followed by neither its end nor a line break")]
    Broken,
    /// The boundary is empty, or longer than [`MAX_BOUNDARY_BYTES`].
    #[error("the form's boundary is empty or longer than {MAX_BOUNDARY_BYTES} bytes")]
    Boundary,
}

/// Where in the form the next byte is, as multer reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Before the first `--` and boundary, which may be anywhere.
    Preamble,
    /// After a delimiter: `--` ends the form; else spaces and tabs, a line break, and the
    /// header section, up to the first empty line after that line break.
    Headers,
    /// The data of a part, up to the next line break, `--` and boundary.
    Data,
    /// After the closing delimiter, of which multer reads nothing.
    End,
}

/// A search for one pattern through the frames of a body, at a cost that follows the
/// frames and not the pattern's length: the searcher is built once, and what the bytes
/// so far end with of the pattern is carried from frame to frame as a count (the state
/// of the search of Knuth, Morris and Pratt), not kept as bytes to search again.
#[derive(Debug)]
struct Seeker {
    finder: memmem::Finder<'static>,
    /// For each length of a start of the pattern, the length of the longest shorter
    /// start of the pattern that also ends it.
    fallback: Vec<usize>,
    /// How much of the pattern the bytes so far end with.
    matched: usize,
}

impl Seeker {
    /// A search for `pattern`, which is not empty.
    fn new(pattern: &[u8]) -> Self {
        let mut fallback = vec![0; pattern.len()];
        let mut matched = 0;
        for at in 1..pattern.len() {
            while matched > 0 && pattern[at] != pattern[matched] {
                matched = fallback[matched - 1];
            }
            if pattern[at] == pattern[matched] {
                matched += 1;
            }
            fallback[at] = matched;
        }
        Self {
            finder: memmem::Finder::new(pattern).into_owned(),
            fallback,
            matched: 0,
        }
    }

    fn pattern(&self) -> &[u8] {
        self.finder.needle()
    }

    /// How much of the pattern the bytes so far end with: how far before their end the
    /// pattern may still begin.
    fn matched(&self) -> usize {
        self.matched
    }

    /// Takes the next bytes, and returns where in them the pattern first ends, if it
    /// does; the search then starts anew.
    fn find(&mut self, bytes: &[u8]) -> Option<usize> {
        let length = self.pattern().len();
        // A start of the pattern that the earlier bytes end with is followed byte by
        // byte, until it is the whole pattern or no longer reaches back before `bytes`.
        let mut at = 0;
        while self.matched > at && at < bytes.len() {
            self.matched = self.step(self.matched, bytes[at]);
            at += 1;
            if self.matched == length {
                self.matched = 0;
                return Some(at);
            }
        }
        if self.matched > at {
            return None;
        }
        // Whatever of the pattern is matched now begins within `bytes`.
        let from = at - self.matched;
        if let Some(found) = self.finder.find(&bytes[from..]) {
            self.matched = 0;
            return Some(from + found + length);
        }
        // No pattern ends here, so only the last bytes can begin one.
        let tail = bytes.len().saturating_sub(length - 1).max(from);
        self.matched = bytes[tail..]
            .iter()
            .fold(0, |matched, &byte| self.step(matched, byte));
        None
    }

    /// How much of the pattern the bytes end with once `byte` follows bytes that ended
    /// with `matched` of it, short of the whole.
    fn step(&self, mut matched: usize, byte: u8) -> usize {
        let pattern = self.pattern();
        while matched > 0 && pattern[matched] != byte {
            matched = self.fallback[matched - 1];
        }
        if pattern[matched] == byte {
            matched + 1
        } else {
            0
        }
    }

    /// Starts the search anew, as at the start of a part's headers or data.
    fn restart(&mut self) {
        self.matched = 0;
    }
}

/// The framing of a form, followed frame by frame: what to pass on, and when.
#[derive(Debug)]
struct Framing {
    /// `--` and the boundary: what begins the first delimiter.
    first: Seeker,
    /// A line break, `--` and the boundary: what ends the data of a part.
    delimiter: Seeker,
    /// The empty line that ends a header section.
    headers_end: Seeker,
    stage: Stage,
    /// The bytes held back: of the preamble, or of a header section from right after its
    /// delimiter.
    held: BytesMut,
    /// How many spaces and tabs follow the delimiter of the header section held.
    padding: usize,
    /// Where in `held` the header section begins, once the line break after the padding
    /// has come.
    section: Option<usize>,
    /// How much of `held` was searched for the end of its header section.
    searched: usize,
}

impl Framing {
    fn new(boundary: &str) -> Self {
        let first = [b"--", boundary.as_bytes()].concat();
        let delimiter = [b"\r\n", first.as_slice()].concat();
        Self {
            first: Seeker::new(&first),
            delimiter: Seeker::new(&delimiter),
            headers_end: Seeker::new(HEADERS_END),
            stage: Stage::Preamble,
            held: BytesMut::new(),
            padding: 0,
            section: None,
            searched: 0,
        }
    }

    /// Takes the next frame of the body, and puts what may be passed on into `out`.
    fn feed(&mut self, mut frame: Bytes, out: &mut VecDeque<Bytes>) -> Result<(), Refusal> {
        while !frame.is_empty() {
            frame = match self.stage {
                Stage::Preamble => self.preamble(&frame, out)?,
                Stage::Headers => self.headers(&frame, out)?,
                Stage::Data => self.data(frame, out),
                Stage::End => {
                    out.push_back(frame);
                    Bytes::new()
                }
            };
        }
        Ok(())
    }

    /// What is still held when the body ends, for multer to find the form incomplete.
    fn finish(&mut self) -> Option<Bytes> {
        (!self.held.is_empty()).then(|| self.held.split().freeze())
    }

    /// Holds the preamble back until the first `--` and boundary; returns what follows.
    fn preamble(&mut self, frame: &[u8], out: &mut VecDeque<Bytes>) -> Result<Bytes, Refusal> {
        let before = self.held.len();
        self.held.extend_from_slice(frame);
        let Some(end) = self.first.find(frame).map(|end| before + end) else {
            // The earliest the boundary can still begin.
            let preamble = self.held.len() - self.first.matched();
            return if preamble > MAX_PART_HEADER_BYTES {
                Err(Refusal::TooLong)
            } else {
                Ok(Bytes::new())
            };
        };
        if end - self.first.pattern().len() > MAX_PART_HEADER_BYTES {
            return Err(Refusal::TooLong);
        }
        Ok(self.release(end, Stage::Headers, out))
    }

    /// Holds a header section back, from right after its delimiter to the empty line
    /// that ends it; returns what follows.
    fn headers(&mut self, frame: &[u8], out: &mut VecDeque<Bytes>) -> Result<Bytes, Refusal> {
        self.held.extend_from_slice(frame);
        if self.held.starts_with(b"--") {
            // The closing delimiter: multer reads no further.
            let rest = self.held.split().freeze();
            self.stage = Stage::End;
            out.push_back(rest);
            return Ok(Bytes::new());
        }
        let end = match self.section {
            Some(section) => self.search_headers(section),
            None => self
                .after_padding()?
                .and_then(|section| self.search_headers(section)),
        };
        match end {
            Some(end) if end <= MAX_PART_HEADER_BYTES => Ok(self.release(end, Stage::Data, out)),
            Some(_) => Err(Refusal::TooLong),
            None if self.held.len() >= MAX_PART_HEADER_BYTES => Err(Refusal::TooLong),
            None => Ok(Bytes::new()),
        }
    }

    /// Where the header section held begins, once it is known: multer skips spaces and
    /// tabs, then takes a line break, and only then searches for the end of the
    /// headers. Searching any earlier would take `--B\r\n\r\n` for a whole part while
    /// multer is still in its headers.
    fn after_padding(&mut self) -> Result<Option<usize>, Refusal> {
        let skipped = self.held[self.padding..]
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        self.padding += skipped;
        match self.held.get(self.padding..self.padding + 2) {
            Some(b"\r\n") => {
                let section = self.padding + 2;
                self.section = Some(section);
                self.searched = section;
                Ok(Some(section))
            }
            Some(_) => Err(Refusal::Broken),
            None => Ok(None),
        }
    }

    /// Searches what was held since the last search for the end of the header section
    /// that begins at `section`; returns where it ends.
    fn search_headers(&mut self, section: usize) -> Option<usize> {
        let from = self.searched.max(section);
        self.searched = self.held.len();
        self.headers_end
            .find(&self.held[from..])
            .map(|end| from + end)
    }

    /// Passes a part's data on as it comes, up to and with the delimiter that ends it;
    /// returns what follows the delimiter.
    fn data(&mut self, mut frame: Bytes, out: &mut VecDeque<Bytes>) -> Bytes {
        let Some(end) = self.delimiter.find(&frame) else {
            out.push_back(frame);
            return Bytes::new();
        };
        let rest = frame.split_off(end);
        out.push_back(frame);
        self.restart(Stage::Headers);
        rest
    }

    /// Passes on the first `end` bytes held and moves to `stage`; returns the rest.
    fn release(&mut self, end: usize, stage: Stage, out: &mut VecDeque<Bytes>) -> Bytes {
        let rest = self.held.split_off(end).freeze();
        out.push_back(self.held.split().freeze());
        self.restart(stage);
        rest
    }

    /// Moves to `stage`, as at its start.
    fn restart(&mut self, stage: Stage) {
        self.stage = stage;
        self.padding = 0;
        self.section = None;
        self.searched = 0;
        self.delimiter.restart();
        self.headers_end.restart();
    }
}

/// A form's body as multer should read it: [`Framing`] over the body's frames. A refused
/// form is read to its end first, as [`limits::discard`] reads what is left of a refused
/// request, and then fails once.
struct BoundedForm {
    body: BodyDataStream,
    framing: Framing,
    ready: VecDeque<Bytes>,
}

impl BoundedForm {
    /// The frames to hand the parser of a form with this boundary, sent with `headers`.
    ///
    /// A boundary that is empty or longer than [`MAX_BOUNDARY_BYTES`] is refused when
    /// the parser first asks for a frame, before any of the body is read: the route has
    /// asked for the form by then, so what it answers before it reads one (a missing
    /// session, say) comes first.
    fn frames(
        body: BodyDataStream,
        boundary: &str,
        headers: &HeaderMap,
    ) -> impl Stream<Item = Result<Bytes, axum::Error>> + Send + 'static {
        if boundary.is_empty() || boundary.len() > MAX_BOUNDARY_BYTES {
            // A client that waits to send the body (`Expect: 100-continue`) is not asked to.
            let leftover = (!limits::waits_to_send(headers)).then_some(body);
            let refused = Self::refuse(leftover, Refusal::Boundary);
            return Either::Left(futures_util::stream::once(refused));
        }
        let form = Self {
            body,
            framing: Framing::new(boundary),
            ready: VecDeque::new(),
        };
        Either::Right(futures_util::stream::unfold(
            Some(form),
            |form| async move {
                let mut form = form?;
                loop {
                    if let Some(frame) = form.ready.pop_front() {
                        return Some((Ok(frame), Some(form)));
                    }
                    match form.body.next().await {
                        Some(Ok(frame)) => {
                            if let Err(refusal) = form.framing.feed(frame, &mut form.ready) {
                                let refused = Self::refuse(Some(form.body), refusal).await;
                                return Some((refused, None));
                            }
                        }
                        Some(Err(error)) => return Some((Err(error), None)),
                        None => return form.framing.finish().map(|held| (Ok(held), None)),
                    }
                }
            },
        ))
    }

    /// Fails a form for `refusal`, once the `leftover` of its body, if its client sends
    /// it, is read and thrown away.
    async fn refuse(
        leftover: Option<BodyDataStream>,
        refusal: Refusal,
    ) -> Result<Bytes, axum::Error> {
        tracing::debug!(%refusal, "a form was refused");
        if let Some(body) = leftover {
            limits::discard(body, 0).await;
        }
        Err(axum::Error::new(refusal))
    }
}

/// The boundary of a request's body, if it is a multipart form, read as axum's
/// `Multipart` reads it.
fn boundary_of(headers: &HeaderMap) -> Option<String> {
    let content_type = headers.get(CONTENT_TYPE)?.to_str().ok()?;
    multer::parse_boundary(content_type).ok()
}

/// A refused form, read field by field to be thrown away.
impl limits::Leftover for &mut Multipart {
    async fn next_piece(&mut self, allowance: u64) -> Option<u64> {
        let mut field = self.next_field().await.ok()??;
        let mut read: u64 = 0;
        while read <= allowance
            && let Ok(Some(chunk)) = field.chunk().await
        {
            read = read.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        }
        Some(read)
    }
}

/// Puts [`BoundedForm`] in front of whatever reads the body of a multipart form; any
/// other request passes as it came.
pub(crate) async fn bound_part_headers(request: Request, next: Next) -> Response {
    let Some(boundary) = boundary_of(request.headers()) else {
        return next.run(request).await;
    };
    let (parts, body) = request.into_parts();
    let body = BoundedForm::frames(body.into_data_stream(), &boundary, &parts.headers);
    let body = Body::from_stream(body);
    next.run(Request::from_parts(parts, body)).await
}

#[cfg(test)]
mod tests;

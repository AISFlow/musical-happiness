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

use std::collections::VecDeque;

use axum::body::{Body, BodyDataStream, Bytes};
use axum::extract::{Multipart, Request};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::middleware::Next;
use axum::response::Response;
use bytes::BytesMut;
use futures_util::{Stream, StreamExt as _};
use memchr::memmem;

use super::limits;

/// The longest preamble, and the longest header section of a part, that a form may have,
/// in bytes: from right after the delimiter that opens the part to the empty line that
/// ends its headers. A browser's or an HTTP library's header section of a file is a
/// `Content-Disposition` with a name and a file name and a `Content-Type`: well under
/// 1 KiB, with room for a long file name.
pub(crate) const MAX_PART_HEADER_BYTES: usize = 16 * 1024;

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

/// The framing of a form, followed frame by frame: what to pass on, and when.
#[derive(Debug)]
struct Framing {
    /// `--` and the boundary: what begins the first delimiter.
    first: Vec<u8>,
    /// A line break, `--` and the boundary: what ends the data of a part.
    delimiter: Vec<u8>,
    stage: Stage,
    /// The bytes held back: of the preamble, or of a header section from right after its
    /// delimiter.
    held: BytesMut,
    /// How much of `held` was searched without finding its end.
    searched: usize,
    /// The last bytes of a part's data passed on, in which a delimiter may begin.
    tail: Vec<u8>,
}

impl Framing {
    fn new(boundary: &str) -> Self {
        let first = [b"--", boundary.as_bytes()].concat();
        let delimiter = [b"\r\n", first.as_slice()].concat();
        Self {
            first,
            delimiter,
            stage: Stage::Preamble,
            held: BytesMut::new(),
            searched: 0,
            tail: Vec::new(),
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
        self.held.extend_from_slice(frame);
        let from = self.searched.saturating_sub(self.first.len() - 1);
        let Some(at) = memmem::find(&self.held[from..], &self.first).map(|at| from + at) else {
            self.searched = self.held.len();
            // The earliest the boundary can still begin.
            let preamble = self.held.len().saturating_sub(self.first.len() - 1);
            return if preamble > MAX_PART_HEADER_BYTES {
                Err(Refusal::TooLong)
            } else {
                Ok(Bytes::new())
            };
        };
        if at > MAX_PART_HEADER_BYTES {
            return Err(Refusal::TooLong);
        }
        Ok(self.release(at + self.first.len(), Stage::Headers, out))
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
        // multer skips spaces and tabs, then takes a line break, and only then searches
        // for the end of the headers: searching any earlier would take `--B\r\n\r\n` for
        // a whole part while multer is still in its headers.
        let padding = self
            .held
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t'));
        let section = match padding {
            Some(padding) if self.held.len() >= padding + 2 => {
                if self.held[padding..padding + 2] != *b"\r\n" {
                    return Err(Refusal::Broken);
                }
                Some(padding + 2)
            }
            _ => None,
        };
        let end = section.and_then(|section| {
            let from = section.max(self.searched.saturating_sub(HEADERS_END.len() - 1));
            memmem::find(&self.held[from..], HEADERS_END).map(|at| from + at + HEADERS_END.len())
        });
        match end {
            Some(end) if end <= MAX_PART_HEADER_BYTES => Ok(self.release(end, Stage::Data, out)),
            Some(_) => Err(Refusal::TooLong),
            None if self.held.len() >= MAX_PART_HEADER_BYTES => Err(Refusal::TooLong),
            None => {
                self.searched = self.held.len();
                Ok(Bytes::new())
            }
        }
    }

    /// Passes a part's data on as it comes, up to and with the delimiter that ends it;
    /// returns what follows the delimiter.
    fn data(&mut self, mut frame: Bytes, out: &mut VecDeque<Bytes>) -> Bytes {
        let across = {
            let reach = frame.len().min(self.delimiter.len() - 1);
            let seam = [self.tail.as_slice(), &frame[..reach]].concat();
            memmem::find(&seam, &self.delimiter)
                .filter(|at| *at < self.tail.len())
                .map(|at| at + self.delimiter.len() - self.tail.len())
        };
        let end = across
            .or_else(|| memmem::find(&frame, &self.delimiter).map(|at| at + self.delimiter.len()));
        let Some(end) = end else {
            // Only the last bytes can begin a delimiter that the next frame ends.
            let kept = self.delimiter.len() - 1;
            if frame.len() >= kept {
                self.tail.clear();
                self.tail.extend_from_slice(&frame[frame.len() - kept..]);
            } else {
                self.tail.extend_from_slice(&frame);
                let excess = self.tail.len().saturating_sub(kept);
                self.tail.drain(..excess);
            }
            out.push_back(frame);
            return Bytes::new();
        };
        let rest = frame.split_off(end);
        out.push_back(frame);
        self.tail.clear();
        self.searched = 0;
        self.stage = Stage::Headers;
        rest
    }

    /// Passes on the first `end` bytes held and moves to `stage`; returns the rest.
    fn release(&mut self, end: usize, stage: Stage, out: &mut VecDeque<Bytes>) -> Bytes {
        let rest = self.held.split_off(end).freeze();
        out.push_back(self.held.split().freeze());
        self.searched = 0;
        self.stage = stage;
        rest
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
    /// The frames to hand the parser of a form with this boundary.
    fn frames(
        body: BodyDataStream,
        boundary: &str,
    ) -> impl Stream<Item = Result<Bytes, axum::Error>> + Send + 'static {
        let form = Self {
            body,
            framing: Framing::new(boundary),
            ready: VecDeque::new(),
        };
        futures_util::stream::unfold(Some(form), |form| async move {
            let mut form = form?;
            loop {
                if let Some(frame) = form.ready.pop_front() {
                    return Some((Ok(frame), Some(form)));
                }
                match form.body.next().await {
                    Some(Ok(frame)) => {
                        if let Err(refusal) = form.framing.feed(frame, &mut form.ready) {
                            tracing::debug!(%refusal, "a form was refused");
                            limits::discard(form.body, 0).await;
                            return Some((Err(axum::Error::new(refusal)), None));
                        }
                    }
                    Some(Err(error)) => return Some((Err(error), None)),
                    None => return form.framing.finish().map(|held| (Ok(held), None)),
                }
            }
        })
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
    let body = Body::from_stream(BoundedForm::frames(body.into_data_stream(), &boundary));
    next.run(Request::from_parts(parts, body)).await
}

#[cfg(test)]
mod tests;

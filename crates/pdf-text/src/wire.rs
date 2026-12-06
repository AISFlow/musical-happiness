//! The protocol between the parent and the child, both ends of it.
//!
//! The parent writes a [`Request`] of fixed size to the child's standard input (the
//! length of the PDF, the limits and the parent's process id), then the bytes of the
//! PDF, as many as the request says, and closes it. The child answers on its standard
//! output with [`REPLY_MAGIC`] and then frames, numbers little-endian:
//!
//! * `P`, a page: its number (`u32`), the length (`u32`) and that many bytes of its
//!   text, UTF-8 in NFC. Pages come in order from 1.
//! * `U`, an unreadable page: its number (`u32`). It takes its place in the order, and
//!   its text is empty.
//! * `E`, the end: one byte, the limit the child reached (0 none, 1 pages, 2 the text
//!   of a page, 3 the text of the document). Nothing follows.
//! * `R`, a refusal: one byte, why (1 encrypted, 2 malformed, 3 unavailable), a length
//!   (`u16`) and that many bytes of UTF-8, the detail. Nothing follows; pages before it
//!   count for nothing.
//!
//! The parent reads the answer into the types it stands for, and nothing else.

use std::io::{self, Write};
use std::num::{NonZeroU32, NonZeroU64};

use crate::error::ProtocolError;
use crate::limits::Limits;
use crate::page::{LimitReached, PageNumber, PageText, Truncation};

/// What a request begins with.
const REQUEST_MAGIC: [u8; 8] = *b"FVPDFQ02";

/// What an answer begins with.
const REPLY_MAGIC: [u8; 8] = *b"FVPDFR01";

/// The bytes of a request: the magic, the length of the PDF, five limits and the
/// parent's process id.
pub(crate) const REQUEST_BYTES: usize = 8 + 8 + 4 + 4 + 8 + 8 + 4 + 4;

/// The most bytes of the detail of a refusal.
pub(crate) const DETAIL_BYTES: u16 = 256;

/// The bytes of a page's frame besides its text: the tag, the number and the length.
const PAGE_FRAME_BYTES: u64 = 1 + 4 + 4;

/// The limits the child holds itself to; those of the parent alone (the size of the
/// input, the wall clock) stay in the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChildLimits {
    pub(crate) pages: NonZeroU32,
    pub(crate) page_text_bytes: NonZeroU32,
    pub(crate) total_text_bytes: NonZeroU64,
    pub(crate) address_space_bytes: NonZeroU64,
    pub(crate) cpu_seconds: NonZeroU32,
}

/// What the parent asks: how many bytes of PDF follow, and the limits. It says who
/// it is: a child whose parent is another process was orphaned before it could arrange
/// to die with it, and ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) pdf_bytes: u64,
    pub(crate) limits: ChildLimits,
    pub(crate) parent: u32,
}

impl Request {
    /// The request of this process for a PDF of `pdf_bytes` under `limits`.
    pub(crate) fn new(limits: &Limits, pdf_bytes: u64) -> Self {
        Self {
            parent: std::process::id(),
            pdf_bytes,
            limits: ChildLimits {
                pages: limits.pages,
                page_text_bytes: limits.page_text_bytes,
                total_text_bytes: limits.total_text_bytes,
                address_space_bytes: limits.address_space_bytes,
                cpu_seconds: limits.cpu_seconds,
            },
        }
    }

    /// The request as it is written.
    pub(crate) fn encode(&self) -> [u8; REQUEST_BYTES] {
        let mut bytes = Vec::with_capacity(REQUEST_BYTES);
        bytes.extend_from_slice(&REQUEST_MAGIC);
        bytes.extend_from_slice(&self.pdf_bytes.to_le_bytes());
        bytes.extend_from_slice(&self.limits.pages.get().to_le_bytes());
        bytes.extend_from_slice(&self.limits.page_text_bytes.get().to_le_bytes());
        bytes.extend_from_slice(&self.limits.total_text_bytes.get().to_le_bytes());
        bytes.extend_from_slice(&self.limits.address_space_bytes.get().to_le_bytes());
        bytes.extend_from_slice(&self.limits.cpu_seconds.get().to_le_bytes());
        bytes.extend_from_slice(&self.parent.to_le_bytes());
        bytes
            .try_into()
            .expect("the fields of a request add up to REQUEST_BYTES")
    }

    /// The request in `bytes`, unless they are not one.
    pub(crate) fn decode(bytes: &[u8; REQUEST_BYTES]) -> Option<Self> {
        let mut reader = Reader { bytes };
        if reader.take(REQUEST_MAGIC.len())? != REQUEST_MAGIC {
            return None;
        }
        Some(Self {
            pdf_bytes: reader.u64()?,
            limits: ChildLimits {
                pages: NonZeroU32::new(reader.u32()?)?,
                page_text_bytes: NonZeroU32::new(reader.u32()?)?,
                total_text_bytes: NonZeroU64::new(reader.u64()?)?,
                address_space_bytes: NonZeroU64::new(reader.u64()?)?,
                cpu_seconds: NonZeroU32::new(reader.u32()?)?,
            },
            parent: reader.u32()?,
        })
    }
}

/// Why the child gives no pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The PDF needs a password.
    Encrypted,
    /// The reader could not open the PDF; the detail is its own.
    Malformed(String),
    /// The child could not hold itself to its limits.
    Unavailable(String),
}

/// What the child answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The pages read, those of them unreadable, and the limit that left text out.
    Read {
        pages: Vec<PageText>,
        unreadable: Vec<PageNumber>,
        truncated: Option<Truncation>,
    },
    /// No pages, and why.
    Refused(Refusal),
}

/// The most bytes an answer under `limits` takes: what the parent reads at most. A
/// limit of text near `u64::MAX` makes it `u64::MAX`, not an overflow.
pub(crate) fn reply_bound(limits: &Limits) -> u64 {
    let magic = u64::try_from(REPLY_MAGIC.len()).expect("eight bytes are a u64");
    let pages = u64::from(limits.pages.get()) * PAGE_FRAME_BYTES;
    let ending = 1 + 1 + 2 + u64::from(DETAIL_BYTES);
    (magic + pages + ending).saturating_add(limits.total_text_bytes.get())
}

/// Writes the beginning of an answer.
pub(crate) fn write_start(output: &mut impl Write) -> io::Result<()> {
    output.write_all(&REPLY_MAGIC)
}

/// Writes the frame of a page. `text` fits in a frame: it is no longer than the limit
/// of a page, which is a `u32`.
pub(crate) fn write_page(
    output: &mut impl Write,
    number: PageNumber,
    text: &str,
) -> io::Result<()> {
    let length = u32::try_from(text.len()).map_err(io::Error::other)?;
    output.write_all(b"P")?;
    output.write_all(&number.get().to_le_bytes())?;
    output.write_all(&length.to_le_bytes())?;
    output.write_all(text.as_bytes())
}

/// Writes the frame of a page that could not be read.
pub(crate) fn write_unreadable(output: &mut impl Write, number: PageNumber) -> io::Result<()> {
    output.write_all(b"U")?;
    output.write_all(&number.get().to_le_bytes())
}

/// Writes the end of an answer of pages.
pub(crate) fn write_end(output: &mut impl Write, limit: Option<LimitReached>) -> io::Result<()> {
    let code = match limit {
        None => 0,
        Some(LimitReached::Pages) => 1,
        Some(LimitReached::PageText) => 2,
        Some(LimitReached::TotalText) => 3,
    };
    output.write_all(&[b'E', code])
}

/// Writes a refusal, its detail cut to [`DETAIL_BYTES`] on a character's boundary.
pub(crate) fn write_refusal(output: &mut impl Write, refusal: &Refusal) -> io::Result<()> {
    let (code, detail) = match refusal {
        Refusal::Encrypted => (1, ""),
        Refusal::Malformed(detail) => (2, detail.as_str()),
        Refusal::Unavailable(detail) => (3, detail.as_str()),
    };
    let detail = crate::text::cut_at_boundary(detail, usize::from(DETAIL_BYTES));
    let length = u16::try_from(detail.len()).map_err(io::Error::other)?;
    output.write_all(&[b'R', code])?;
    output.write_all(&length.to_le_bytes())?;
    output.write_all(detail.as_bytes())
}

/// The answer in `bytes`, as an answer under `limits` may be.
///
/// # Errors
///
/// Says where `bytes` is not such an answer.
pub(crate) fn decode_reply(bytes: &[u8], limits: &Limits) -> Result<Answer, ProtocolError> {
    let mut frames = Frames::new(bytes, limits)?;
    loop {
        let ending = frames.next().map_err(|stop| match stop {
            Stop::Cut(reason) | Stop::Garbled(reason) => ProtocolError::Garbled(reason),
        })?;
        let Some(ending) = ending else { continue };
        frames.reader.finish()?;
        return Ok(match ending {
            Ending::End(limit) => Answer::Read {
                pages: frames.pages,
                unreadable: frames.unreadable,
                truncated: limit.map(Truncation::from),
            },
            Ending::Refused(refusal) => Answer::Refused(refusal),
        });
    }
}

/// The pages whole at the front of the answer of a child that ended before it
/// finished it: those before the frame the bytes end in, or before the end of the
/// answer, the pages and those of them unreadable. `None` if the bytes are not the
/// front of an answer of pages: garbled (something after the end among them), or a
/// refusal, whole or cut short.
pub(crate) fn decode_front(
    bytes: &[u8],
    limits: &Limits,
) -> Option<(Vec<PageText>, Vec<PageNumber>)> {
    let mut frames = Frames::new(bytes, limits).ok()?;
    loop {
        match frames.next() {
            Ok(None) => {}
            Ok(Some(Ending::End(_))) => {
                let whole = frames.reader.finish().is_ok();
                return whole.then_some((frames.pages, frames.unreadable));
            }
            Err(Stop::Cut(_)) => return Some((frames.pages, frames.unreadable)),
            Ok(Some(Ending::Refused(_))) | Err(Stop::Garbled(_)) => return None,
        }
    }
}

/// Why a frame was not read: the reason, as [`ProtocolError::Garbled`] says it.
enum Stop {
    /// The bytes end before the frame does: an answer cut short.
    Cut(&'static str),
    /// The frame breaks the protocol.
    Garbled(&'static str),
}

/// What ends an answer.
enum Ending {
    /// The end of the pages, and the limit the child reached.
    End(Option<LimitReached>),
    /// A refusal.
    Refused(Refusal),
}

/// The frames of an answer, read in order, and the pages read so far.
struct Frames<'bytes, 'limits> {
    reader: Reader<'bytes>,
    limits: &'limits Limits,
    pages: Vec<PageText>,
    unreadable: Vec<PageNumber>,
    text_bytes: u64,
}

impl<'bytes, 'limits> Frames<'bytes, 'limits> {
    /// The frames after the magic at the front of `bytes`.
    fn new(bytes: &'bytes [u8], limits: &'limits Limits) -> Result<Self, ProtocolError> {
        let mut reader = Reader { bytes };
        if reader.take(REPLY_MAGIC.len()) != Some(REPLY_MAGIC.as_slice()) {
            return Err(ProtocolError::Garbled("it does not begin as an answer"));
        }
        Ok(Self {
            reader,
            limits,
            pages: Vec::new(),
            unreadable: Vec::new(),
            text_bytes: 0,
        })
    }

    /// Reads the next frame: a page joins the pages (`None`), an end or a refusal is
    /// returned.
    fn next(&mut self) -> Result<Option<Ending>, Stop> {
        let tag = self
            .reader
            .u8()
            .ok_or(Stop::Cut("it ends without an end"))?;
        match tag {
            b'P' | b'U' => self.page(tag).map(|()| None),
            b'E' => {
                let limit = match self.reader.u8() {
                    Some(0) => None,
                    Some(1) => Some(LimitReached::Pages),
                    Some(2) => Some(LimitReached::PageText),
                    Some(3) => Some(LimitReached::TotalText),
                    None => return Err(Stop::Cut("its end is unknown")),
                    Some(_) => return Err(Stop::Garbled("its end is unknown")),
                };
                Ok(Some(Ending::End(limit)))
            }
            // A refusal cut short is no front of pages: it garbles the answer.
            b'R' => refusal(&mut self.reader)
                .map(|refusal| Some(Ending::Refused(refusal)))
                .map_err(|stop| match stop {
                    Stop::Cut(reason) | Stop::Garbled(reason) => Stop::Garbled(reason),
                }),
            _ => Err(Stop::Garbled("a frame is unknown")),
        }
    }

    /// The frame of a page after its `tag`: `P` with its text, `U` unreadable.
    fn page(&mut self, tag: u8) -> Result<(), Stop> {
        let number = self.reader.u32().ok_or(Stop::Cut("a page is cut short"))?;
        let expected = u32::try_from(self.pages.len() + 1).ok();
        let number = PageNumber::new(number)
            .filter(|number| Some(number.get()) == expected)
            .ok_or(Stop::Garbled("a page is out of order"))?;
        if number.get() > self.limits.pages.get() {
            return Err(Stop::Garbled("it has more pages than the limit"));
        }
        if tag == b'U' {
            self.unreadable.push(number);
            self.pages.push(PageText::unreadable(number));
            return Ok(());
        }
        let text = page_text(&mut self.reader, self.limits)?;
        self.text_bytes += u64::try_from(text.len()).expect("a page's length is a u32");
        if self.text_bytes > self.limits.total_text_bytes.get() {
            return Err(Stop::Garbled("its text is over the limit of the document"));
        }
        let page = PageText::new(number, text).ok_or(Stop::Garbled("a page is not in NFC"))?;
        self.pages.push(page);
        Ok(())
    }
}

/// The text of a page's frame, after its number.
fn page_text(reader: &mut Reader<'_>, limits: &Limits) -> Result<String, Stop> {
    let length = reader.u32().ok_or(Stop::Cut("a page is cut short"))?;
    if length > limits.page_text_bytes.get() {
        return Err(Stop::Garbled("a page's text is over the limit of a page"));
    }
    let text = reader
        .take_u32(length)
        .ok_or(Stop::Cut("a page is cut short"))?;
    utf8(text).ok_or(Stop::Garbled("a page is not UTF-8"))
}

/// The refusal of an `R` frame, after its tag.
fn refusal(reader: &mut Reader<'_>) -> Result<Refusal, Stop> {
    let code = reader.u8().ok_or(Stop::Cut("a refusal is cut short"))?;
    let length = reader.u16().ok_or(Stop::Cut("a refusal is cut short"))?;
    if length > DETAIL_BYTES {
        return Err(Stop::Garbled("a refusal's detail is too long"));
    }
    let detail = reader
        .take(usize::from(length))
        .ok_or(Stop::Cut("a refusal is cut short"))?;
    let detail = utf8(detail).ok_or(Stop::Garbled("a refusal's detail is not UTF-8"))?;
    match code {
        1 => Ok(Refusal::Encrypted),
        2 => Ok(Refusal::Malformed(detail)),
        3 => Ok(Refusal::Unavailable(detail)),
        _ => Err(Stop::Garbled("a refusal is unknown")),
    }
}

/// `bytes` as text, if they are UTF-8.
fn utf8(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

/// Bytes read from the front.
struct Reader<'bytes> {
    bytes: &'bytes [u8],
}

impl<'bytes> Reader<'bytes> {
    /// The next `count` bytes, if there are as many.
    fn take(&mut self, count: usize) -> Option<&'bytes [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    /// The next `count` bytes, if there are as many.
    fn take_u32(&mut self, count: u32) -> Option<&'bytes [u8]> {
        self.take(usize::try_from(count).ok()?)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// Nothing is left.
    fn finish(&self) -> Result<(), ProtocolError> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(ProtocolError::Garbled("something follows its end"))
        }
    }
}

#[cfg(test)]
mod tests;

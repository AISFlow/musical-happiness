//! The base64 of an `.enex` attachment, decoded a piece at a time as it is read: once
//! while the export is read, for the MD5 its `<en-media hash>` names it by and its size,
//! and again from the same span of the uploaded file when it is stored, into the blob
//! sink. Neither holds more of it than a piece in memory.

use std::fs::File;
use std::io::{self, BufRead as _, BufReader, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};

use super::super::bundle_stream::EntryStream;
use crate::error::{AppError, Reason};

/// Base64 as Evernote writes it, its padding read whether it is there or not.
const ENGINE: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// How much of the uploaded file is read at a time when an attachment is stored.
const READ_BYTES: usize = 64 * 1024;

/// Where the base64 of an attachment is in the uploaded file, and what it decodes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Base64Span {
    /// The offset of its first byte in the file.
    pub(crate) start: u64,
    /// How many bytes of the file it is, its line breaks included.
    pub(crate) len: u64,
    /// How many bytes it decodes to.
    pub(crate) decoded_bytes: u64,
}

impl Base64Span {
    /// The decoded bytes of the span of the file at `path`, as a stream of at most
    /// `limit` bytes. It fails if they are not the bytes the span was read as.
    pub(crate) fn stream(&self, path: &Path, limit: u64) -> EntryStream {
        let span = self.clone();
        let path: PathBuf = path.to_owned();
        EntryStream::spawn(move |writer| span.decode_into(&path, limit, writer))
    }

    fn decode_into(
        &self,
        path: &Path,
        limit: u64,
        writer: &mut dyn io::Write,
    ) -> Result<u64, AppError> {
        let unreadable =
            |error: io::Error| AppError::internal(format_args!("cannot read the .enex: {error}"));
        let mut file = File::open(path).map_err(unreadable)?;
        file.seek(SeekFrom::Start(self.start)).map_err(unreadable)?;
        let mut text = BufReader::with_capacity(READ_BYTES, file.take(self.len));
        let mut decoder = Decoder::default();
        let mut written: u64 = 0;
        let mut out = |bytes: &[u8]| -> io::Result<()> {
            written = written.saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            if written > limit {
                return Err(io::Error::other(format!(
                    "an attachment of the .enex is larger than {limit} bytes"
                )));
            }
            writer.write_all(bytes)
        };
        loop {
            let piece = text.fill_buf().map_err(unreadable)?;
            if piece.is_empty() {
                break;
            }
            let read = piece.len();
            decoder
                .push(piece, &mut out)
                .map_err(|error| changed(&error))?;
            text.consume(read);
        }
        decoder.finish(&mut out).map_err(|error| changed(&error))?;
        if written != self.decoded_bytes {
            return Err(AppError::internal(
                "an attachment of the .enex changed while it was imported",
            ));
        }
        Ok(written)
    }
}

fn changed(error: &io::Error) -> AppError {
    if error.kind() == io::ErrorKind::Other {
        AppError::too_large(error.to_string(), 0).with_reason(Reason::ArchiveEntryTooLarge)
    } else {
        AppError::bad_request(format_args!(
            "an attachment of the .enex is not base64: {error}"
        ))
    }
}

/// Decodes base64 a piece at a time, its spaces and line breaks left out.
#[derive(Debug, Default)]
pub(super) struct Decoder {
    /// The letters read and not decoded yet: fewer than four after each piece.
    pending: Vec<u8>,
    /// Whether the padding (`=`) was read: nothing may follow it but the `=` that end
    /// its group of four.
    padded: bool,
    decoded: Vec<u8>,
}

impl Decoder {
    /// Decodes the whole groups of four letters of what was read with `text`, giving the
    /// bytes to `out`.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a letter that is not of base64, or one after the padding (a `=`
    /// past the group it ends too), and what `out` fails with.
    pub(super) fn push(
        &mut self,
        text: &[u8],
        out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        for &byte in text {
            if byte.is_ascii_whitespace() {
                continue;
            }
            // Once padded, only the `=` that fill its group may come: the group is whole
            // when what is held is, so nothing past the padding is ever held.
            if self.padded && (byte != b'=' || self.pending.len().is_multiple_of(4)) {
                return Err(not_base64("a letter after the padding"));
            }
            self.padded |= byte == b'=';
            self.pending.push(byte);
        }
        let whole = self.pending.len() / 4 * 4;
        if whole == 0 {
            return Ok(());
        }
        self.decode(whole, out)
    }

    /// Decodes what is left, giving the bytes to `out`.
    ///
    /// # Errors
    ///
    /// `InvalidData` if what is left is not base64.
    pub(super) fn finish(mut self, out: &mut dyn FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let all = self.pending.len();
        self.decode(all, out)
    }

    fn decode(
        &mut self,
        count: usize,
        out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.decoded.clear();
        ENGINE
            .decode_vec(&self.pending[..count], &mut self.decoded)
            .map_err(|error| not_base64(&error.to_string()))?;
        self.pending.drain(..count);
        out(&self.decoded)
    }
}

fn not_base64(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_owned())
}

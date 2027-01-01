//! Minimal zero-dependency bounded streaming XML reader for OOXML and HWPX parts.

use std::io::Read;

use super::normalize::TextCollector;

mod markup;

use markup::handle_markup;

/// Size of each read chunk pulled from the underlying XML stream.
const READ_CHUNK: usize = 8 * 1024;
/// Maximum bytes buffered for one XML character/entity reference (`&...;`).
const MAX_ENTITY_LEN: usize = 16;

/// Whether an XML start tag is open (`<tag>`) or self-closing (`<tag/>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TagKind {
    /// Opening tag that will be closed by a matching `</tag>`.
    Open,
    /// Self-closing empty element tag (`<tag/>`).
    SelfClosing,
}

/// Whether buffered character data should be emitted into the collector or discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextMode {
    Emit,
    Skip,
}

/// Callbacks driven by [`parse_xml`] for each XML construct encountered.
pub(crate) trait XmlHandler {
    /// Called on an opening tag (`<name ...>`) or empty tag (`<name .../>`).
    fn on_start(&mut self, name: &str, kind: TagKind, out: &mut TextCollector);
    /// Called on a closing tag (`</name>`).
    fn on_end(&mut self, name: &str, out: &mut TextCollector);
    /// Whether character data inside the current element should be collected.
    fn text_mode(&self) -> TextMode;
    /// Whether [`XmlHandler::on_namespace`] is to be told what each start tag declares.
    fn reads_namespaces(&self) -> bool {
        false
    }
    /// A namespace the next start tag declares: its prefix (`""` for the default one) and
    /// its name, `""` where the name was longer than the parser keeps.
    fn on_namespace(&mut self, _prefix: &str, _namespace: &str) {}
}

/// Returns the local part of an XML qualified name (after `:`, or the whole name).
pub(crate) fn local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

/// Bounded streaming byte source that deducts every byte read from a shared `budget`.
struct ByteSource<'a, R> {
    reader: R,
    budget: &'a mut u64,
    buf: [u8; READ_CHUNK],
    pos: usize,
    len: usize,
    eof: bool,
}

impl<'a, R: Read> ByteSource<'a, R> {
    fn new(reader: R, budget: &'a mut u64) -> Self {
        Self {
            reader,
            budget,
            buf: [0; READ_CHUNK],
            pos: 0,
            len: 0,
            eof: false,
        }
    }

    fn refill(&mut self) -> bool {
        if self.eof || *self.budget == 0 {
            self.eof = true;
            return false;
        }
        let max_read = usize::try_from(*self.budget)
            .unwrap_or(READ_CHUNK)
            .min(READ_CHUNK);
        match self.reader.read(&mut self.buf[..max_read]) {
            Ok(0) | Err(_) => {
                self.eof = true;
                false
            }
            Ok(read) => {
                *self.budget = self.budget.saturating_sub(u64::try_from(read).unwrap_or(0));
                self.pos = 0;
                self.len = read;
                true
            }
        }
    }

    fn next_byte(&mut self) -> Option<u8> {
        if self.pos >= self.len && !self.refill() {
            return None;
        }
        let byte = self.buf[self.pos];
        self.pos += 1;
        Some(byte)
    }

    fn peek_byte(&mut self) -> Option<u8> {
        if self.pos >= self.len && !self.refill() {
            return None;
        }
        Some(self.buf[self.pos])
    }
}

/// Streams XML from `reader`, deducting bytes from `budget` and forwarding text/tags to
/// `handler` until EOF, budget exhaustion, or `out.is_full()`.
pub(crate) fn parse_xml<R: Read, H: XmlHandler>(
    reader: R,
    budget: &mut u64,
    handler: &mut H,
    out: &mut TextCollector,
) {
    let mut src = ByteSource::new(reader, budget);
    let mut text_buf = Vec::with_capacity(256);
    while !out.is_full() {
        let Some(byte) = src.next_byte() else {
            flush_text(&mut text_buf, handler.text_mode(), out);
            break;
        };
        if byte == b'<' {
            flush_text(&mut text_buf, handler.text_mode(), out);
            if !handle_markup(&mut src, handler, out) {
                break;
            }
            continue;
        }
        if handler.text_mode() == TextMode::Emit {
            if byte == b'&' {
                flush_text(&mut text_buf, TextMode::Emit, out);
                if let Some(decoded) = read_entity(&mut src) {
                    out.push_char(decoded);
                }
            } else {
                text_buf.push(byte);
                if text_buf.len() >= 1024 {
                    flush_valid_utf8_prefix(&mut text_buf, out);
                }
            }
        }
    }
}

/// Flushes complete UTF-8 sequences from `buf`, keeping up to 3 trailing incomplete bytes.
fn flush_valid_utf8_prefix(buf: &mut Vec<u8>, out: &mut TextCollector) {
    let mut offset = 0;
    while offset < buf.len() {
        match std::str::from_utf8(&buf[offset..]) {
            Ok(valid) => {
                out.push_str(valid);
                buf.clear();
                return;
            }
            Err(error) => {
                let valid_len = error.valid_up_to();
                if valid_len > 0
                    && let Ok(valid) = std::str::from_utf8(&buf[offset..offset + valid_len])
                {
                    out.push_str(valid);
                }
                offset += valid_len;
                if let Some(bad_len) = error.error_len() {
                    offset += bad_len;
                } else {
                    let remaining = buf.len() - offset;
                    buf.copy_within(offset.., 0);
                    buf.truncate(remaining);
                    return;
                }
            }
        }
    }
    buf.clear();
}

/// Flushes all remaining bytes in `buf` at a tag boundary or EOF.
fn flush_text(buf: &mut Vec<u8>, mode: TextMode, out: &mut TextCollector) {
    if mode == TextMode::Skip || buf.is_empty() {
        buf.clear();
        return;
    }
    let decoded = String::from_utf8_lossy(buf);
    out.push_str(&decoded);
    buf.clear();
}

/// Decodes an XML entity reference after `&`. Returns `None` if malformed, unterminated,
/// or unrecognized.
fn read_entity<R: Read>(src: &mut ByteSource<'_, R>) -> Option<char> {
    let mut buf = [0_u8; MAX_ENTITY_LEN];
    let mut len = 0;
    let mut terminated = false;
    while let Some(byte) = src.peek_byte() {
        if byte == b';' {
            let _ = src.next_byte();
            terminated = true;
            break;
        }
        if byte == b'<' || byte == b'&' || byte.is_ascii_whitespace() || len >= MAX_ENTITY_LEN {
            return None;
        }
        buf[len] = byte;
        len += 1;
        let _ = src.next_byte();
    }
    if !terminated {
        return None;
    }
    let entity = std::str::from_utf8(&buf[..len]).ok()?;
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        numeric if numeric.starts_with("#x") || numeric.starts_with("#X") => {
            u32::from_str_radix(&numeric[2..], 16)
                .ok()
                .and_then(char::from_u32)
        }
        numeric if numeric.starts_with('#') => {
            numeric[1..].parse::<u32>().ok().and_then(char::from_u32)
        }
        _ => None,
    }
}

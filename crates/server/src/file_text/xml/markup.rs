//! One construct of markup of an XML stream, read after its `<`: a start or an end tag
//! with the namespaces it declares, a comment, a CDATA section, a declaration or a
//! processing instruction.

use std::io::Read;

use super::super::normalize::TextCollector;
use super::{ByteSource, TagKind, TextMode, XmlHandler, flush_text, flush_valid_utf8_prefix};

/// Maximum bytes kept for a single XML tag name before truncating safely.
const MAX_TAG_NAME: usize = 256;
/// Maximum bytes kept of an attribute's name or of a namespace's name.
const MAX_DECLARED: usize = 1024;

/// The attribute a start tag is reading, for a handler that reads its namespaces.
#[derive(Default)]
struct Attribute {
    name: Vec<u8>,
    value: Vec<u8>,
    named: bool,
    cut: bool,
}

impl Attribute {
    fn name_byte(&mut self, byte: u8) {
        if byte == b'=' {
            self.named = true;
        } else if !self.named && !byte.is_ascii_whitespace() && self.name.len() < MAX_DECLARED {
            self.name.push(byte);
        }
    }

    fn value_byte(&mut self, byte: u8) {
        if self.value.len() < MAX_DECLARED {
            self.value.push(byte);
        } else {
            self.cut = true;
        }
    }

    /// The value ended: tells `handler` of it if it declares a namespace, and reads the next.
    fn end(&mut self, handler: &mut impl XmlHandler) {
        let declared = std::mem::take(self);
        let prefix = match declared.name.as_slice() {
            b"xmlns" => Some(""),
            name => name
                .strip_prefix(b"xmlns:")
                .and_then(|prefix| std::str::from_utf8(prefix).ok()),
        };
        if let Some(prefix) = prefix {
            let namespace = std::str::from_utf8(&declared.value).unwrap_or_default();
            handler.on_namespace(prefix, if declared.cut { "" } else { namespace });
        }
    }
}

/// Parses one markup construct after `<`. Returns `false` on EOF.
pub(super) fn handle_markup<R: Read, H: XmlHandler>(
    src: &mut ByteSource<'_, R>,
    handler: &mut H,
    out: &mut TextCollector,
) -> bool {
    let Some(first) = src.next_byte() else {
        return false;
    };
    match first {
        b'/' => handle_end_tag(src, handler, out),
        b'?' => skip_until_pair(src, b'?', b'>'),
        b'!' => handle_bang(src, handler, out),
        byte => handle_start_tag(src, byte, handler, out),
    }
}

fn handle_end_tag<R: Read, H: XmlHandler>(
    src: &mut ByteSource<'_, R>,
    handler: &mut H,
    out: &mut TextCollector,
) -> bool {
    let mut name = Vec::new();
    let mut saw_space = false;
    while let Some(byte) = src.next_byte() {
        if byte == b'>' {
            if let Ok(tag) = std::str::from_utf8(&name)
                && !tag.is_empty()
            {
                handler.on_end(tag, out);
            }
            return true;
        }
        if byte.is_ascii_whitespace() {
            saw_space = true;
        } else if !saw_space && name.len() < MAX_TAG_NAME {
            name.push(byte);
        }
    }
    false
}

fn handle_start_tag<R: Read, H: XmlHandler>(
    src: &mut ByteSource<'_, R>,
    first: u8,
    handler: &mut H,
    out: &mut TextCollector,
) -> bool {
    let mut name = Vec::new();
    let mut in_name = !first.is_ascii_whitespace() && first != b'/' && first != b'>';
    if in_name {
        name.push(first);
    }
    let mut last_non_ws = first;
    let mut quote: Option<u8> = None;
    if first == b'>' {
        return true;
    }
    let mut attribute = handler.reads_namespaces().then(Attribute::default);
    while let Some(byte) = src.next_byte() {
        if let Some(q) = quote {
            if byte == q {
                quote = None;
                if let Some(attribute) = attribute.as_mut() {
                    attribute.end(handler);
                }
            } else if let Some(attribute) = attribute.as_mut() {
                attribute.value_byte(byte);
            }
            continue;
        }
        if byte == b'>' {
            if let Ok(tag) = std::str::from_utf8(&name)
                && !tag.is_empty()
            {
                let kind = if last_non_ws == b'/' {
                    TagKind::SelfClosing
                } else {
                    TagKind::Open
                };
                handler.on_start(tag, kind, out);
            }
            return true;
        }
        if in_name {
            if byte.is_ascii_whitespace() || byte == b'/' {
                in_name = false;
            } else if name.len() < MAX_TAG_NAME {
                name.push(byte);
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
            last_non_ws = byte;
            continue;
        } else if let Some(attribute) = attribute.as_mut() {
            attribute.name_byte(byte);
        }
        if !byte.is_ascii_whitespace() {
            last_non_ws = byte;
        }
    }
    false
}

fn handle_bang<R: Read, H: XmlHandler>(
    src: &mut ByteSource<'_, R>,
    handler: &mut H,
    out: &mut TextCollector,
) -> bool {
    let Some(second) = src.next_byte() else {
        return false;
    };
    if second == b'-' {
        if src.peek_byte() == Some(b'-') {
            let _ = src.next_byte();
            return skip_comment(src);
        }
        return skip_declaration(src);
    }
    if second == b'[' {
        let mut prefix = [0_u8; 6];
        for slot in &mut prefix {
            let Some(byte) = src.next_byte() else {
                return false;
            };
            *slot = byte;
        }
        if &prefix == b"CDATA[" {
            return read_cdata(src, handler.text_mode(), out);
        }
    }
    skip_declaration(src)
}

fn read_cdata<R: Read>(
    src: &mut ByteSource<'_, R>,
    mode: TextMode,
    out: &mut TextCollector,
) -> bool {
    let mut buf = Vec::with_capacity(256);
    let mut brackets = 0_usize;
    while !out.is_full() {
        let Some(byte) = src.next_byte() else {
            flush_text(&mut buf, mode, out);
            return false;
        };
        if byte == b']' {
            brackets = brackets.saturating_add(1);
            if mode == TextMode::Emit && brackets >= 1024 {
                buf.extend(std::iter::repeat_n(b']', brackets - 2));
                flush_valid_utf8_prefix(&mut buf, out);
                brackets = 2;
            }
            continue;
        }
        if byte == b'>' && brackets >= 2 {
            if mode == TextMode::Emit {
                buf.extend(std::iter::repeat_n(b']', brackets - 2));
                flush_text(&mut buf, TextMode::Emit, out);
            }
            return true;
        }
        if mode == TextMode::Emit {
            buf.extend(std::iter::repeat_n(b']', brackets));
            buf.push(byte);
            if buf.len() >= 1024 {
                flush_valid_utf8_prefix(&mut buf, out);
            }
        }
        brackets = 0;
    }
    true
}

fn skip_comment<R: Read>(src: &mut ByteSource<'_, R>) -> bool {
    let mut dashes = 0_usize;
    while let Some(byte) = src.next_byte() {
        if byte == b'-' {
            dashes += 1;
        } else if byte == b'>' && dashes >= 2 {
            return true;
        } else {
            dashes = 0;
        }
    }
    false
}

fn skip_until_pair<R: Read>(src: &mut ByteSource<'_, R>, first: u8, second: u8) -> bool {
    let mut prev = 0_u8;
    while let Some(byte) = src.next_byte() {
        if prev == first && byte == second {
            return true;
        }
        prev = byte;
    }
    false
}

fn skip_declaration<R: Read>(src: &mut ByteSource<'_, R>) -> bool {
    let mut depth = 0_usize;
    let mut quote: Option<u8> = None;
    while let Some(byte) = src.next_byte() {
        if let Some(q) = quote {
            if byte == q {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'[' => depth = depth.saturating_add(1),
            b']' => depth = depth.saturating_sub(1),
            b'>' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

//! The tags of the strict parser: an end tag against the open ones, a start tag and its
//! attributes, each bounded.

use std::io::Read;

use super::super::xml::TagKind;
use super::{
    MAX_ATTR_VALUE, MAX_ATTRS_PER_TAG, MAX_NAME_LEN, MAX_XML_DEPTH, StrictByteSource,
    StructuredXmlHandler, XmlAttr, XmlStrictError, read_entity_strict,
};

pub(super) fn handle_end_tag<R: Read, H: StructuredXmlHandler>(
    src: &mut StrictByteSource<'_, R>,
    stack: &mut Vec<String>,
    handler: &mut H,
) -> Result<(), XmlStrictError> {
    let mut name = Vec::new();
    let mut saw_space = false;
    while let Some(byte) = src.next_byte()? {
        if byte == b'>' {
            let tag = std::str::from_utf8(&name).map_err(|_| XmlStrictError::Malformed)?;
            if tag.is_empty() {
                return Err(XmlStrictError::Malformed);
            }
            let opened = stack.pop().ok_or(XmlStrictError::Malformed)?;
            if opened != tag {
                return Err(XmlStrictError::Malformed);
            }
            handler.on_end(tag).map_err(XmlStrictError::Handler)?;
            return Ok(());
        }
        if byte.is_ascii_whitespace() {
            saw_space = true;
        } else if saw_space {
            return Err(XmlStrictError::Malformed);
        } else {
            if name.len() >= MAX_NAME_LEN {
                return Err(XmlStrictError::Malformed);
            }
            name.push(byte);
        }
    }
    Err(XmlStrictError::Malformed)
}

pub(super) fn handle_start_tag<R: Read, H: StructuredXmlHandler>(
    src: &mut StrictByteSource<'_, R>,
    first: u8,
    stack: &mut Vec<String>,
    attrs: &mut Vec<XmlAttr>,
    saw_root: &mut bool,
    handler: &mut H,
) -> Result<(), XmlStrictError> {
    if first.is_ascii_whitespace() || first == b'/' || first == b'>' || first == b'<' {
        return Err(XmlStrictError::Malformed);
    }
    let mut name = vec![first];
    let mut ended_with = None;
    while let Some(byte) = src.next_byte()? {
        if byte.is_ascii_whitespace() || byte == b'/' || byte == b'>' {
            ended_with = Some(byte);
            break;
        }
        if byte == b'<' || name.len() >= MAX_NAME_LEN {
            return Err(XmlStrictError::Malformed);
        }
        name.push(byte);
    }
    let stop = ended_with.ok_or(XmlStrictError::Malformed)?;
    let tag = std::str::from_utf8(&name)
        .map_err(|_| XmlStrictError::Malformed)?
        .to_owned();
    attrs.clear();

    let kind = match stop {
        b'>' => TagKind::Open,
        b'/' => {
            if src.next_byte()? != Some(b'>') {
                return Err(XmlStrictError::Malformed);
            }
            TagKind::SelfClosing
        }
        _ => read_attributes_strict(src, attrs)?,
    };

    if *saw_root && stack.is_empty() {
        return Err(XmlStrictError::Malformed);
    }
    *saw_root = true;
    if kind == TagKind::Open {
        if stack.len() >= MAX_XML_DEPTH {
            return Err(XmlStrictError::Malformed);
        }
        stack.push(tag.clone());
    }
    handler
        .on_start(&tag, attrs, kind)
        .map_err(XmlStrictError::Handler)
}

fn read_attributes_strict<R: Read>(
    src: &mut StrictByteSource<'_, R>,
    attrs: &mut Vec<XmlAttr>,
) -> Result<TagKind, XmlStrictError> {
    loop {
        let byte = skip_ws_strict(src)?.ok_or(XmlStrictError::Malformed)?;
        if byte == b'>' {
            return Ok(TagKind::Open);
        }
        if byte == b'/' {
            if src.next_byte()? != Some(b'>') {
                return Err(XmlStrictError::Malformed);
            }
            return Ok(TagKind::SelfClosing);
        }
        let attr_name = read_attr_name(src, byte)?;
        let eq = skip_ws_strict(src)?;
        if eq != Some(b'=') {
            return Err(XmlStrictError::Malformed);
        }
        let quote = skip_ws_strict(src)?;
        if quote != Some(b'"') && quote != Some(b'\'') {
            return Err(XmlStrictError::Malformed);
        }
        let (value, truncated) = read_attr_value(src, quote.unwrap_or(b'"'))?;
        if attrs.len() < MAX_ATTRS_PER_TAG {
            attrs.push(XmlAttr {
                name: attr_name,
                value,
                truncated,
            });
        }
    }
}

fn skip_ws_strict<R: Read>(
    src: &mut StrictByteSource<'_, R>,
) -> Result<Option<u8>, XmlStrictError> {
    while let Some(byte) = src.next_byte()? {
        if !byte.is_ascii_whitespace() {
            return Ok(Some(byte));
        }
    }
    Ok(None)
}

fn read_attr_name<R: Read>(
    src: &mut StrictByteSource<'_, R>,
    first: u8,
) -> Result<String, XmlStrictError> {
    if first == b'=' || first == b'<' || first == b'"' || first == b'\'' {
        return Err(XmlStrictError::Malformed);
    }
    let mut name = vec![first];
    while let Some(byte) = src.peek_byte()? {
        if byte.is_ascii_whitespace() || byte == b'=' {
            break;
        }
        if byte == b'<' || byte == b'>' || byte == b'/' || name.len() >= MAX_NAME_LEN {
            return Err(XmlStrictError::Malformed);
        }
        let _ = src.next_byte()?;
        name.push(byte);
    }
    String::from_utf8(name).map_err(|_| XmlStrictError::Malformed)
}

fn read_attr_value<R: Read>(
    src: &mut StrictByteSource<'_, R>,
    quote: u8,
) -> Result<(String, bool), XmlStrictError> {
    let mut raw = Vec::new();
    let mut truncated = false;
    while let Some(byte) = src.next_byte()? {
        if byte == quote {
            return match String::from_utf8(raw) {
                Ok(text) => Ok((text, truncated)),
                Err(err) if truncated && err.utf8_error().error_len().is_none() => {
                    let valid_up_to = err.utf8_error().valid_up_to();
                    let mut bytes = err.into_bytes();
                    bytes.truncate(valid_up_to);
                    let text = String::from_utf8(bytes).map_err(|_| XmlStrictError::Malformed)?;
                    Ok((text, true))
                }
                Err(_) => Err(XmlStrictError::Malformed),
            };
        }
        if byte == b'&' {
            let decoded = read_entity_strict(src)?;
            let mut ch_buf = [0_u8; 4];
            let bytes = decoded.encode_utf8(&mut ch_buf).as_bytes();
            if raw.len().saturating_add(bytes.len()) <= MAX_ATTR_VALUE {
                raw.extend_from_slice(bytes);
            } else {
                truncated = true;
            }
        } else if raw.len() < MAX_ATTR_VALUE {
            raw.push(byte);
        } else {
            truncated = true;
        }
    }
    Err(XmlStrictError::Malformed)
}

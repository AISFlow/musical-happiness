//! Linear-time single-pass HTML sanitization and cell normalization for Anki `.tsv` import.

use super::quote::unguard_formula_cell;

/// Maximum byte length of an HTML entity body between `&` and `;` (e.g. `#x10FFFF`).
const MAX_ENTITY_BODY_BYTES: usize = 12;

/// How imported TSV cells should be decoded and sanitized after RFC unquoting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsvFieldFormat {
    /// Strip HTML tags, scripts, styles, and decode HTML entities in one linear pass.
    Html,
    /// Treat cells as literal plain text (external `#html:false` without fvoci markers).
    PlainText,
    /// Plain text from fvoci's `#fvoci-format:v1` export: reverses the lossless
    /// apostrophe formula guard while keeping backslashes untouched.
    FvociPlain,
}

/// Sanitizes one RFC-unquoted TSV field into safe plain text: strips HTML tags, scripts,
/// and styles in HTML mode, preserves literal backslashes in plain-text modes, reverses
/// fvoci's lossless formula-guard apostrophe in `#fvoci-format:v1` mode, and removes
/// disallowed control characters.
#[must_use]
pub fn sanitize_import_field(raw: &str, format: TsvFieldFormat) -> String {
    let text = match format {
        TsvFieldFormat::Html => strip_html_single_pass(raw),
        TsvFieldFormat::PlainText => raw.to_owned(),
        TsvFieldFormat::FvociPlain => unguard_formula_cell(raw).to_owned(),
    };
    strip_control_chars(&text).trim().to_owned()
}

pub(super) fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect()
}

/// Single-pass HTML tag stripper and entity decoder.
///
/// Discards `<script>...</script>`, `<style>...</style>`, HTML comments, and every tag
/// `<...>` (preserving `<` when followed by whitespace or digits such as `$a < b$` or
/// `x < 5`), converts `<br>`, `<div>`, `<li>`, and `</p>` boundaries to newlines, and
/// decodes basic entities once without double-decoding.
fn strip_html_single_pass(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<'
            && let Some((next_i, emit_newline)) = consume_html_construct(input, i)
        {
            if emit_newline && !out.ends_with('\n') && !out.is_empty() {
                out.push('\n');
            }
            i = next_i;
            continue;
        }
        if bytes[i] == b'&'
            && let Some((decoded, next_i)) = decode_entity(input, i)
        {
            out.push(decoded);
            i = next_i;
            continue;
        }
        let ch = input[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn consume_html_construct(input: &str, start: usize) -> Option<(usize, bool)> {
    let rest = &input[start + 1..];
    if rest.starts_with("!--") {
        let end = rest
            .find("-->")
            .map_or(input.len(), |pos| start + 1 + pos + 3);
        return Some((end, false));
    }
    let first = rest.as_bytes().first().copied()?;
    if !(first.is_ascii_alphabetic() || first == b'/' || first == b'!') {
        return None;
    }
    let close = find_tag_close(input, start + 1).unwrap_or(input.len());
    let tag_inner = input[start + 1..close.min(input.len())].trim();
    let name = tag_name(tag_inner);
    let after_tag = if close < input.len() {
        close + 1
    } else {
        close
    };

    if (name.eq_ignore_ascii_case("script") || name.eq_ignore_ascii_case("style"))
        && !tag_inner.starts_with('/')
    {
        let close_end =
            find_rawtext_close(input, after_tag, name.as_bytes()).unwrap_or(input.len());
        return Some((close_end, false));
    }

    let is_break = name.eq_ignore_ascii_case("br")
        || name.eq_ignore_ascii_case("p")
        || name.eq_ignore_ascii_case("div")
        || name.eq_ignore_ascii_case("li");
    Some((after_tag, is_break))
}

/// Zero-allocation case-insensitive byte scan for `</{tag}` followed by `>`, ASCII
/// whitespace, or `/`, returning the byte offset immediately after the closing `>`.
fn find_rawtext_close(input: &str, from: usize, tag: &[u8]) -> Option<usize> {
    let bytes = input.as_bytes();
    let needle_len = 2 + tag.len();
    let mut i = from;
    while i + needle_len < bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + needle_len].eq_ignore_ascii_case(tag)
        {
            let next = bytes[i + needle_len];
            if next == b'>' {
                return Some(i + needle_len + 1);
            }
            if next.is_ascii_whitespace() || next == b'/' {
                let close_end =
                    find_tag_close(input, i + needle_len).map_or(input.len(), |gt| gt + 1);
                return Some(close_end);
            }
        }
        i += 1;
    }
    None
}

fn find_tag_close(input: &str, from: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = from;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            Some(_) | None => {}
        }
        i += 1;
    }
    None
}

fn tag_name(tag_inner: &str) -> &str {
    let stripped = tag_inner.trim_start_matches('/').trim_start();
    let len = stripped
        .bytes()
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    &stripped[..len]
}

fn decode_entity(input: &str, start: usize) -> Option<(char, usize)> {
    let rest = &input[start + 1..];
    let semi = rest
        .as_bytes()
        .iter()
        .take(MAX_ENTITY_BODY_BYTES + 1)
        .position(|&b| b == b';')?;
    if semi == 0 {
        return None;
    }
    let body = &rest[..semi];
    let next = start + 1 + semi + 1;
    let decoded = match body {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => decode_numeric_entity(body)?,
    };
    Some((decoded, next))
}

fn decode_numeric_entity(body: &str) -> Option<char> {
    let digits = body.strip_prefix('#')?;
    let code = if let Some(hex) = digits
        .strip_prefix('x')
        .or_else(|| digits.strip_prefix('X'))
    {
        u32::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse::<u32>().ok()?
    };
    if code == 0 {
        return None;
    }
    char::from_u32(code)
}

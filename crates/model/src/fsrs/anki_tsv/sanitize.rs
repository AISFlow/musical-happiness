//! Single-pass HTML sanitization and cell normalization for Anki `.tsv` import/export.

use crate::csv_cell::{guarded_csv_text, runs_as_formula};

/// Sanitizes an exported TSV cell for `#fvoci-escape:v1`: escapes backslashes, newlines,
/// and tabs before neutralizing spreadsheet formula prefixes via [`guarded_csv_text`].
#[must_use]
pub(super) fn sanitize_export_cell(raw: &str) -> String {
    let mut single_line = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => single_line.push_str("\\\\"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                single_line.push_str("\\n");
            }
            '\n' => single_line.push_str("\\n"),
            '\t' => single_line.push_str("\\t"),
            c if c.is_control() => {}
            c => single_line.push(c),
        }
    }
    guarded_csv_text(&single_line).into_owned()
}

/// How imported TSV cells should be decoded and sanitized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsvFieldFormat {
    /// Strip HTML tags, scripts, styles, and decode HTML entities in one pass.
    Html,
    /// Treat cells as literal plain text (external `#html:false` without fvoci escaping).
    PlainText,
    /// Decode fvoci's lossless `#fvoci-escape:v1` escaping and formula-guard prefix.
    FvociEscaped,
}

/// Sanitizes one imported TSV field into safe plain text: strips HTML tags/scripts/styles
/// in HTML mode, preserves literal backslashes in external plain-text mode, decodes only
/// fvoci's own escape pairs (`\\`, `\n`, `\t`) and formula-guard apostrophe in
/// `#fvoci-escape:v1` mode, and removes disallowed control characters.
#[must_use]
pub fn sanitize_import_field(raw: &str, format: TsvFieldFormat) -> String {
    let text = match format {
        TsvFieldFormat::Html => {
            let unquoted = unquote_tsv_cell(raw);
            strip_html_single_pass(&unquoted)
        }
        TsvFieldFormat::PlainText => unquote_tsv_cell(raw),
        TsvFieldFormat::FvociEscaped => {
            let unguarded = raw
                .strip_prefix('\'')
                .filter(|rest| runs_as_formula(rest))
                .unwrap_or(raw);
            decode_fvoci_escapes(unguarded)
        }
    };
    strip_control_chars(&text).trim().to_owned()
}

pub(super) fn strip_control_chars(text: &str) -> String {
    text.chars()
        .filter(|&ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
        .collect()
}

fn unquote_tsv_cell(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        let inner = &trimmed[1..trimmed.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '"' && chars.peek() == Some(&'"') {
                let _ = chars.next();
            }
            out.push(ch);
        }
        out
    } else {
        raw.to_owned()
    }
}

fn decode_fvoci_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') | None => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Single-pass HTML tag stripper and entity decoder.
///
/// Discards `<script>...</script>`, `<style>...</style>`, HTML comments, and every tag
/// `<...>` (preserving `<` when followed by whitespace or digits such as `$a < b$` or
/// `x < 5`), converts `<br>`, `<div>`, and `</p>` boundaries to newlines, and decodes
/// basic entities once without double-decoding.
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

    if matches!(name.as_str(), "script" | "style") && !tag_inner.starts_with('/') {
        let end_marker = format!("</{name}");
        let lower_tail = input[after_tag..].to_ascii_lowercase();
        if let Some(pos) = lower_tail.find(&end_marker) {
            let close_start = after_tag + pos;
            let close_end = find_tag_close(input, close_start + 1)
                .map_or(input.len(), |gt| (gt + 1).min(input.len()));
            return Some((close_end, false));
        }
        return Some((input.len(), false));
    }

    let is_break = matches!(name.as_str(), "br" | "p" | "div" | "li");
    Some((after_tag, is_break))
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

fn tag_name(tag_inner: &str) -> String {
    let stripped = tag_inner.trim_start_matches('/').trim_start();
    stripped
        .bytes()
        .take_while(u8::is_ascii_alphanumeric)
        .map(|b| char::from(b.to_ascii_lowercase()))
        .collect()
}

fn decode_entity(input: &str, start: usize) -> Option<(char, usize)> {
    let rest = &input[start + 1..];
    let semi = rest.find(';')?;
    if semi == 0 || semi > 12 {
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

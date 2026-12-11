//! Secrets set by name: a name that ends like one of the server's secrets
//! (`embed_api_key`, `ses_secret_access_key`, `smtp_password`, `*_token`) set to a
//! literal that looks like a secret of its kind.

use std::ops::Range;
use std::path::Path;

use super::rules::{
    AWS_KEY_ID_CHARS, Hits, NAMED_SECRET, distinct_bytes, ends_with_ignoring_case, hit,
    is_placeholder, is_secret, is_word_byte,
};

/// The secrets the server is configured with, in lowercase: each configuration's
/// `SECRET_KEYS`, and the sealing key, the metrics token and the SMTP password (a test
/// keeps the list as the configuration has it). Set by one of these names (or its
/// `FVOCI_` variable), a value is refused from eight characters on, signs and all: a
/// deployed secret may be short.
pub(super) const CONFIGURED: [&str; 12] = [
    "accounting_data_token",
    "ai_api_key",
    "anthropic_api_key",
    "cloudflare_api_token",
    "embed_api_key",
    "google_maps_api_key",
    "mail_events_secret",
    "map_tiles_s3_secret_access_key",
    "metrics_token",
    "secret_key",
    "ses_secret_access_key",
    "smtp_password",
];

/// Endings of the other names a secret is set by, in lowercase: every name made like
/// the configured ones, and passwords. A value of one of these is refused when it looks
/// generated: a test's password or a field's name is not.
const SECRET_NAME_ENDINGS: [&str; 8] = [
    "api_key",
    "apikey",
    "secret_key",
    "access_key",
    "token",
    "secret",
    "password",
    "passwd",
];

/// A name that ends in this is set to a key ID, which is shorter than a secret:
/// `map_tiles_s3_access_key_id`.
const KEY_ID_ENDING: &str = "access_key_id";

/// The last letters of the endings above, in either case: most separators follow a name
/// that ends in none of them, and are passed over at once.
const LAST_LETTERS: &[u8] = b"yYnNtTdD";

/// The fewest characters of a generated secret set by another name.
const MIN_SECRET_CHARS: usize = 20;

/// The fewest characters of a value set by a configured name: a short one is still one.
const MIN_CONFIGURED_CHARS: usize = 8;

/// Extensions of source code, which sets a secret only as a quoted literal: a bare
/// value after a name there is an expression (`embed_api_key: config.embed_api_key,`).
const CODE_EXTENSIONS: [&str; 22] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "svelte", "vue", "py", "go", "java", "kt",
    "swift", "c", "h", "cc", "cpp", "cs", "rb", "php",
];

/// How a text sets values.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Syntax {
    /// Source code: a secret is a quoted literal.
    Code,
    /// A configuration, a script, a document or a message: also a bare value after a
    /// name that starts its line (`FVOCI_EMBED_API_KEY=…`, `api_token: …`).
    Config,
}

impl Syntax {
    pub(super) fn of(file: &str) -> Self {
        let code = Path::new(file)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                CODE_EXTENSIONS
                    .iter()
                    .any(|code| extension.eq_ignore_ascii_case(code))
            });
        if code { Self::Code } else { Self::Config }
    }
}

/// What a name says its value is.
#[derive(Clone, Copy)]
enum Kind {
    KeyId,
    Configured,
    Secret,
}

impl Kind {
    fn of(name: &str) -> Option<Self> {
        let ends = |endings: &[&str]| {
            endings
                .iter()
                .any(|ending| ends_with_ignoring_case(name, ending))
        };
        let lower = name.to_ascii_lowercase();
        let bare = lower.strip_prefix("fvoci_").unwrap_or(&lower);
        if ends(&[KEY_ID_ENDING]) {
            Some(Self::KeyId)
        } else if CONFIGURED.contains(&bare) {
            Some(Self::Configured)
        } else if ends(&SECRET_NAME_ENDINGS) {
            Some(Self::Secret)
        } else {
            None
        }
    }

    fn refuses(self, value: &str) -> bool {
        match self {
            Self::KeyId => is_key_id(value),
            Self::Configured => is_configured_value(value),
            Self::Secret => is_secret(value, MIN_SECRET_CHARS),
        }
    }
}

/// What is set by a name that ends like a secret's (`FVOCI_EMBED_API_KEY=…`,
/// `"ses_secret_access_key": "…"`, `smtp_password = "…"`) to a literal that looks like
/// one: quoted, or bare where `syntax` sets values so.
pub(super) fn check(text: &str, syntax: Syntax, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for separator in ['=', ':'] {
        for (at, _) in text.match_indices(separator) {
            if is_operator(bytes, at) || !ends_in_a_last_letter(bytes, at) {
                continue;
            }
            let (start, name) = name_before(&text[..at]);
            if start >= 2 && &bytes[start - 2..start] == b"${" {
                // A shell's `${NAME:-…}`: what follows is no value of the name.
                continue;
            }
            let Some(kind) = Kind::of(name) else {
                continue;
            };
            if let Some(value) = value_after(text, start, at, syntax)
                && kind.refuses(&text[value.clone()])
            {
                hits.push(hit(start, value, format!("{NAMED_SECRET} ({name})")));
            }
        }
    }
}

/// `==`, `=>`, `<=`, `!=`, `::` and the like are no assignment.
fn is_operator(bytes: &[u8], at: usize) -> bool {
    let before = at.checked_sub(1).map(|index| bytes[index]);
    let after = bytes.get(at + 1).copied();
    matches!(before, Some(b'=' | b'!' | b'<' | b'>' | b':'))
        || matches!(after, Some(b'=' | b'>' | b':'))
}

/// Whether the name before the separator at `at` (past spaces and a closing quote) ends
/// in a letter an ending ends in.
fn ends_in_a_last_letter(bytes: &[u8], at: usize) -> bool {
    bytes[..at]
        .iter()
        .rev()
        .find(|&&byte| !matches!(byte, b' ' | b'\t' | b'"' | b'\''))
        .is_some_and(|last| LAST_LETTERS.contains(last))
}

/// The name before a separator (past spaces and one closing quote), and where it
/// starts in `head`.
fn name_before(head: &str) -> (usize, &str) {
    let head = head.trim_end_matches([' ', '\t']);
    let head = head.strip_suffix(['"', '\'']).unwrap_or(head);
    let start = head
        .bytes()
        .rposition(|byte| !(is_word_byte(byte) || byte == b'-'))
        .map_or(0, |index| index + 1);
    (start, &head[start..])
}

/// Where the value after the separator at `at` is: a quoted literal on the line (in
/// code, also past a type: `const TOKEN: &str = "…"`), or, where `syntax` allows, a bare
/// word after a name that starts its line (past `export` or a list's `-`). A variable, a
/// template or an expression is none.
fn value_after(text: &str, name_start: usize, at: usize, syntax: Syntax) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let mut from = at + 1;
    while matches!(bytes.get(from), Some(b' ' | b'\t')) {
        from += 1;
    }
    let value = match bytes.get(from) {
        Some(&quote @ (b'"' | b'\'' | b'`')) => quoted(bytes, from + 1, quote)?,
        Some(_) if syntax == Syntax::Code && bytes[at] == b':' => {
            let quote_at = past_a_type(bytes, from)?;
            quoted(bytes, quote_at + 1, bytes[quote_at])?
        }
        Some(_) if syntax == Syntax::Config && starts_its_line(text, name_start) => {
            let end = bytes[from..]
                .iter()
                .position(u8::is_ascii_whitespace)
                .map_or(bytes.len(), |length| from + length);
            // A bare call (`os.getenv(…)`, `env(…)`) is no value; inside quotes it is text.
            if text[from..end].contains('(') {
                return None;
            }
            from..end
        }
        _ => return None,
    };
    (!is_reference(&text[value.clone()])).then_some(value)
}

/// Where the quote is that opens the literal a binding's type leads to: `&str = "`,
/// `&'static str = '`, `string = "`, on the line of the type at `from`.
fn past_a_type(bytes: &[u8], from: usize) -> Option<usize> {
    let type_byte = |byte: &u8| {
        byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'_' | b'&' | b'\'' | b'<' | b'>' | b'[' | b']' | b',' | b':' | b' ' | b'\t'
            )
    };
    let equals = from + bytes[from..].iter().position(|byte| !type_byte(byte))?;
    if bytes[equals] != b'=' || matches!(bytes.get(equals + 1), Some(b'=' | b'>')) {
        return None;
    }
    let quote = equals
        + 1
        + bytes[equals + 1..]
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t'))?;
    matches!(bytes[quote], b'"' | b'\'' | b'`').then_some(quote)
}

/// The text of a quoted literal that starts at `start`, to the quote that closes it on
/// its line, past escaped ones.
fn quoted(bytes: &[u8], start: usize, quote: u8) -> Option<Range<usize>> {
    let mut index = start;
    while let Some(&byte) = bytes.get(index) {
        match byte {
            b'\\' => index += 2,
            b'\n' => return None,
            _ if byte == quote => return Some(start..index),
            _ => index += 1,
        }
    }
    None
}

/// Whether only `export`, a list's `-` or a Dockerfile's `ENV` leads the name at
/// `name_start` on its line.
fn starts_its_line(text: &str, name_start: usize) -> bool {
    let line_start = text[..name_start]
        .rfind('\n')
        .map_or(0, |newline| newline + 1);
    matches!(
        text[line_start..name_start].trim(),
        "" | "export" | "-" | "ENV"
    )
}

/// A variable or a template: `${…}`, `$NAME`, `{{ … }}`, `<…>`, `%(…)s`, `@…`.
fn is_reference(value: &str) -> bool {
    value.starts_with(['$', '{', '<', '%', '@']) || value.contains("${") || value.contains("{{")
}

/// A key ID set by name: AWS's 20 characters or R2's 32 hex digits.
fn is_key_id(value: &str) -> bool {
    let aws = value.len() == AWS_KEY_ID_CHARS
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    let r2 = value.len() == 32 && value.bytes().all(|byte| byte.is_ascii_hexdigit());
    (aws || r2) && !is_placeholder(value)
}

/// A value of a configured secret: eight printable characters or more, no space,
/// letters with a digit or a sign, and no placeholder.
fn is_configured_value(value: &str) -> bool {
    value.len() >= MIN_CONFIGURED_CHARS
        && value.bytes().all(|byte| byte.is_ascii_graphic())
        && distinct_bytes(value) >= MIN_CONFIGURED_CHARS / 2
        && value.bytes().any(|byte| byte.is_ascii_alphabetic())
        && value
            .bytes()
            .any(|byte| byte.is_ascii_digit() || byte.is_ascii_punctuation())
        && !is_placeholder(value)
}

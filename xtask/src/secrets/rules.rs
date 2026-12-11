//! The rules for credentials: object-storage keys, private keys, OCI key fingerprints,
//! bearer tokens, the tokens this server issues and those of services, and secrets set
//! by name.
//!
//! `cargo xtask` runs unoptimized, where a loop over every byte of the repository takes
//! a second; the standard library's searches take a fiftieth of that. So each rule finds
//! where it may match with them (a prefix, a separator) and reads bytes only there.

use std::ops::Range;

use super::named::{self, Syntax};

/// A match: where it starts (for its line), the value it matched (what a fixture is
/// known by), and what it is.
pub(super) struct Hit {
    pub(super) at: usize,
    pub(super) value: Range<usize>,
    pub(super) what: String,
}

/// What the rules found in a text.
pub(super) type Hits = Vec<Hit>;

pub(super) fn hit(at: usize, value: Range<usize>, what: impl Into<String>) -> Hit {
    Hit {
        at,
        value,
        what: what.into(),
    }
}

pub(super) const AWS_KEY_ID: &str = "AWS access key ID";
pub(super) const PRIVATE_KEY: &str = "private key";
pub(super) const OCI_FINGERPRINT: &str = "OCI API key fingerprint";
pub(super) const BEARER: &str = "bearer token";
pub(super) const WEBHOOK_SECRET: &str = "webhook signing secret (whsec_)";
pub(super) const NAMED_SECRET: &str = "secret set by name";

/// The tokens this server issues, with the fewest characters a real one has after the
/// prefix. The prefixes are `API_TOKEN_PREFIX`, `DAV_TOKEN_PREFIX` and
/// `WEBHOOK_SECRET_PREFIX` of `fvoci_model`; a test reads them from there.
pub(super) const SERVER_TOKENS: [(&str, usize, &str); 3] = [
    ("fvoci_pat_", 32, "personal API token (fvoci_pat_)"),
    ("fvoci_dav_", 32, "device token (fvoci_dav_)"),
    ("whsec_", 24, WEBHOOK_SECRET),
];

/// Tokens of the services the server or its developers hold keys of.
const SERVICE_TOKENS: [(&str, usize, &str); 5] = [
    ("AIza", 35, "Google API key"),
    ("sk-ant-", 40, "Anthropic API key"),
    ("sk-proj-", 40, "OpenAI API key"),
    ("ghp_", 36, "GitHub token"),
    ("github_pat_", 60, "GitHub token"),
];

/// How an AWS access key ID starts: a long-lived key, and a temporary one.
const AWS_KEY_ID_STARTS: [&str; 2] = ["AKIA", "ASIA"];

/// The characters of an AWS access key ID.
pub(super) const AWS_KEY_ID_CHARS: usize = 20;

/// The marker that ends the first line of a private key in PEM.
const PRIVATE_KEY_MARKER: &str = "PRIVATE KEY-----";

/// The characters of a base64 line of a PEM body: a placeholder (`MIIE...`) is shorter.
const MIN_KEY_LINE_CHARS: usize = 60;

/// A fingerprint's characters: sixteen hex pairs and the fifteen colons between them.
const FINGERPRINT_CHARS: usize = 16 * 3 - 1;

/// The fewest characters of a bearer token.
const MIN_BEARER_CHARS: usize = 20;

/// How a value that stands for a secret starts, or ends, in lowercase. Only there: a
/// generated secret may hold any of these words inside it.
const PLACEHOLDER_STARTS: [&str; 23] = [
    "example",
    "test",
    "sample",
    "synthetic",
    "placeholder",
    "changeme",
    "change-me",
    "change_me",
    "replace",
    "dummy",
    "your",
    "my-",
    "my_",
    "fake",
    "redacted",
    "secret",
    "password",
    "xxx",
    "todo",
    "none",
    "null",
    "...",
    "\u{2026}",
];
const PLACEHOLDER_ENDS: [&str; 6] = [
    "example",
    "placeholder",
    "changeme",
    "xxx",
    "...",
    "\u{2026}",
];

/// Runs every credential rule on `text`, which sets values as `syntax` does.
pub(super) fn check(text: &str, syntax: Syntax, hits: &mut Hits) {
    private_keys(text, hits);
    aws_key_ids(text, hits);
    tokens(text, hits);
    oci_fingerprints(text, hits);
    bearers(text, hits);
    named::check(text, syntax, hits);
}

/// A `BEGIN … PRIVATE KEY` line followed by key material, on the next line or after a
/// `\n` written in the same string. The value is the first run of key material.
fn private_keys(text: &str, hits: &mut Hits) {
    for (marker, _) in text.match_indices(PRIVATE_KEY_MARKER) {
        let line_start = text[..marker].rfind('\n').map_or(0, |newline| newline + 1);
        let Some(begin) = text[line_start..marker].find("-----BEGIN ") else {
            continue;
        };
        let rest_start = marker + PRIVATE_KEY_MARKER.len();
        let rest = &text[rest_start..];
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let body = if let Some(escape) = rest[..line_end].find("\\n") {
            rest_start + escape..rest_start + line_end
        } else {
            let next = (rest_start + line_end + 1).min(text.len());
            next..text[next..].find('\n').map_or(text.len(), |end| next + end)
        };
        let run = longest_base64_run(&text[body.clone()]);
        if run.len() >= MIN_KEY_LINE_CHARS {
            let value = body.start + run.start..body.start + run.end;
            hits.push(hit(line_start + begin, value, PRIVATE_KEY));
        }
    }
}

/// Where the longest run of base64 characters in `text` is.
fn longest_base64_run(text: &str) -> Range<usize> {
    let base64 = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=');
    let mut longest = 0..0;
    let mut start = None;
    for (index, byte) in text.bytes().chain(*b" ").enumerate() {
        match (base64(byte), start) {
            (true, None) => start = Some(index),
            (false, Some(from)) => {
                if index - from > longest.len() {
                    longest = from..index;
                }
                start = None;
            }
            _ => {}
        }
    }
    longest
}

fn aws_key_ids(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for start in AWS_KEY_ID_STARTS {
        for (at, _) in text.match_indices(start) {
            let Some(key) = bytes.get(at..at + AWS_KEY_ID_CHARS) else {
                continue;
            };
            let is_key = key[start.len()..]
                .iter()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
            if is_key
                && !key.ends_with(b"EXAMPLE")
                && is_word_start(bytes, at)
                && bytes
                    .get(at + AWS_KEY_ID_CHARS)
                    .is_none_or(|&after| !is_word_byte(after))
            {
                hits.push(hit(at, at..at + AWS_KEY_ID_CHARS, AWS_KEY_ID));
            }
        }
    }
}

/// A prefix at the start of a word, followed by enough token characters. The prefix
/// and the length make it a token: no word inside it makes it a stand-in, only a body of
/// one repeated character (`whsec_xxxx…`) does.
fn tokens(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for &(prefix, min_chars, label) in SERVER_TOKENS.iter().chain(&SERVICE_TOKENS) {
        for (at, _) in text.match_indices(prefix) {
            let body = token_run(&text[at + prefix.len()..]);
            if is_word_start(bytes, at) && body.len() >= min_chars && !is_one_character(body) {
                hits.push(hit(at, at..at + prefix.len() + body.len(), label));
            }
        }
    }
}

/// Sixteen hex pairs joined by colons, neither part of a longer such run.
fn oci_fingerprints(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    let joined = |byte: u8| byte.is_ascii_hexdigit() || byte == b':';
    let mut skip_to = 0;
    for (colon, _) in text.match_indices(':') {
        if colon < skip_to || colon < 2 || bytes.get(colon + 3) != Some(&b':') {
            continue;
        }
        let start = colon - 2;
        let Some(window) = bytes.get(start..start + FINGERPRINT_CHARS) else {
            continue;
        };
        let is_fingerprint = window.chunks(3).all(|pair| {
            pair[0].is_ascii_hexdigit()
                && pair[1].is_ascii_hexdigit()
                && pair.get(2).is_none_or(|&separator| separator == b':')
        });
        if is_fingerprint
            && (start == 0 || !joined(bytes[start - 1]))
            && bytes
                .get(start + FINGERPRINT_CHARS)
                .is_none_or(|&after| !joined(after))
        {
            hits.push(hit(
                start,
                start..start + FINGERPRINT_CHARS,
                OCI_FINGERPRINT,
            ));
            skip_to = start + FINGERPRINT_CHARS;
        }
    }
}

/// `Bearer <token>` with a literal token, not a variable or a template.
fn bearers(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for word in ["Bearer ", "bearer ", "BEARER "] {
        for (at, _) in text.match_indices(word) {
            let mut from = at + word.len();
            while bytes.get(from) == Some(&b' ') {
                from += 1;
            }
            let run = secret_run(&text[from..]);
            if is_word_start(bytes, at) && is_secret(run, MIN_BEARER_CHARS) {
                hits.push(hit(at, from..from + run.len(), BEARER));
            }
        }
    }
}

/// Long enough, mixed enough, and no placeholder: what a generated secret looks like.
pub(super) fn is_secret(value: &str, min_chars: usize) -> bool {
    value.len() >= min_chars
        && distinct_bytes(value) >= min_chars / 2
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !is_placeholder(value)
}

pub(super) fn distinct_bytes(value: &str) -> usize {
    let mut seen = [false; 256];
    for byte in value.bytes() {
        seen[usize::from(byte)] = true;
    }
    seen.iter().filter(|&&was| was).count()
}

/// A value of one repeated character, or one that starts or ends like a stand-in.
pub(super) fn is_placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    is_one_character(value)
        || PLACEHOLDER_STARTS
            .iter()
            .any(|start| lower.starts_with(start))
        || PLACEHOLDER_ENDS.iter().any(|end| lower.ends_with(end))
}

fn is_one_character(value: &str) -> bool {
    let first = value.bytes().next();
    value.bytes().all(|byte| Some(byte) == first)
}

fn token_run(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|byte| !(is_word_byte(byte) || byte == b'-'))
        .unwrap_or(text.len());
    &text[..end]
}

pub(super) fn secret_run(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|byte| {
            !(is_word_byte(byte) || matches!(byte, b'-' | b'.' | b'/' | b'+' | b'=' | b'~'))
        })
        .unwrap_or(text.len());
    &text[..end]
}

pub(super) fn ends_with_ignoring_case(name: &str, ending: &str) -> bool {
    name.len() >= ending.len()
        && name.as_bytes()[name.len() - ending.len()..].eq_ignore_ascii_case(ending.as_bytes())
}

/// Whether the match at `at` starts a word: the byte before it is no word's.
pub(super) fn is_word_start(bytes: &[u8], at: usize) -> bool {
    at == 0 || !is_word_byte(bytes[at - 1])
}

pub(super) fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

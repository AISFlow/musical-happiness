//! The rules for credentials: object-storage keys, private keys, OCI key fingerprints,
//! bearer tokens, the tokens this server issues, and secrets set by name.
//!
//! `cargo xtask` runs unoptimized, where a loop over every byte of the repository takes
//! a second; the standard library's searches take a fiftieth of that. So each rule finds
//! where it may match with them (a prefix, a separator) and reads bytes only there.

/// What the rules found in a text: where each match starts, and what it is.
pub(super) type Hits = Vec<(usize, String)>;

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
const AWS_KEY_ID_CHARS: usize = 20;

/// The marker that ends the first line of a private key in PEM.
const PRIVATE_KEY_MARKER: &str = "PRIVATE KEY-----";

/// The characters of a base64 line of a PEM body: a placeholder (`MIIE...`) is shorter.
const MIN_KEY_LINE_CHARS: usize = 60;

/// A fingerprint's characters: sixteen hex pairs and the fifteen colons between them.
const FINGERPRINT_CHARS: usize = 16 * 3 - 1;

/// Endings of the names a secret is set by, in lowercase: those of the server's own keys
/// (`embed_api_key`, `secret_key`, `accounting_data_token`, `mail_events_secret`,
/// `ses_secret_access_key`, `smtp_password`) and of every name made like them.
const SECRET_NAME_ENDINGS: [&str; 7] = [
    "api_key",
    "apikey",
    "secret_key",
    "access_key",
    "token",
    "secret",
    "password",
];

/// A name that ends in this is set to a key ID, which is shorter than a secret:
/// `map_tiles_s3_access_key_id`.
const KEY_ID_ENDING: &str = "access_key_id";

/// The last letters of the endings above, in either case: most separators follow a name
/// that ends in none of them, and are passed over at once.
const LAST_LETTERS: &[u8] = b"yYnNtTdD";

/// The fewest characters of a secret set by name or sent as a bearer token.
const MIN_SECRET_CHARS: usize = 20;

/// Words of a value that stands for a secret instead of being one, in lowercase.
const PLACEHOLDER_WORDS: [&str; 20] = [
    "example",
    "test",
    "sample",
    "synthetic",
    "placeholder",
    "changeme",
    "replace",
    "dummy",
    "your_",
    "your-",
    "fake",
    "secret",
    "password",
    "confidential",
    "redacted",
    "xyzzy",
    "xxxx",
    "abcdef",
    "123456",
    "...",
];

/// Runs every credential rule on `text`.
pub(super) fn check(text: &str, hits: &mut Hits) {
    private_keys(text, hits);
    aws_key_ids(text, hits);
    tokens(text, hits);
    oci_fingerprints(text, hits);
    bearers(text, hits);
    named_secrets(text, hits);
}

/// A `BEGIN … PRIVATE KEY` line followed by key material, on the next line or after a
/// `\n` written in the same string.
fn private_keys(text: &str, hits: &mut Hits) {
    for (marker, _) in text.match_indices(PRIVATE_KEY_MARKER) {
        let line_start = text[..marker].rfind('\n').map_or(0, |newline| newline + 1);
        let Some(begin) = text[line_start..marker].find("-----BEGIN ") else {
            continue;
        };
        let rest = &text[marker + PRIVATE_KEY_MARKER.len()..];
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let body = match line.find("\\n") {
            Some(escape) => &line[escape..],
            None => after.split_once('\n').map_or(after, |(next, _)| next),
        };
        if longest_base64_run(body) >= MIN_KEY_LINE_CHARS {
            hits.push((line_start + begin, PRIVATE_KEY.to_owned()));
        }
    }
}

fn longest_base64_run(text: &str) -> usize {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')))
        .map(str::len)
        .max()
        .unwrap_or(0)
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
                hits.push((at, AWS_KEY_ID.to_owned()));
            }
        }
    }
}

/// A prefix at the start of a word, followed by enough token characters that are not a
/// placeholder.
fn tokens(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for &(prefix, min_chars, label) in SERVER_TOKENS.iter().chain(&SERVICE_TOKENS) {
        for (at, _) in text.match_indices(prefix) {
            let body = token_run(&text[at + prefix.len()..]);
            if is_word_start(bytes, at) && body.len() >= min_chars && !is_placeholder(body) {
                hits.push((at, label.to_owned()));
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
            hits.push((start, OCI_FINGERPRINT.to_owned()));
            skip_to = start + FINGERPRINT_CHARS;
        }
    }
}

/// `Bearer <token>` with a literal token, not a variable or a template.
fn bearers(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    for word in ["Bearer ", "bearer ", "BEARER "] {
        for (at, _) in text.match_indices(word) {
            let rest = text[at + word.len()..].trim_start_matches(' ');
            if is_word_start(bytes, at)
                && !rest.starts_with(['$', '{', '<', '%'])
                && is_secret(secret_run(rest))
            {
                hits.push((at, BEARER.to_owned()));
            }
        }
    }
}

/// What is set by a name that ends like a secret's (`FVOCI_EMBED_API_KEY=…`,
/// `"ses_secret_access_key": "…"`, `api_token: …`) to a literal that looks like one.
fn named_secrets(text: &str, hits: &mut Hits) {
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
            let value = value_after(&text[at + 1..]);
            let refused = if ends_with_ignoring_case(name, KEY_ID_ENDING) {
                is_key_id(value)
            } else {
                SECRET_NAME_ENDINGS
                    .iter()
                    .any(|ending| ends_with_ignoring_case(name, ending))
                    && is_secret(value)
            };
            if refused {
                hits.push((start, format!("{NAMED_SECRET} ({name})")));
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

/// The literal after a separator on its line, or nothing where a variable, a template
/// or a call is set.
fn value_after(tail: &str) -> &str {
    let tail = tail.trim_start_matches([' ', '\t']);
    let tail = tail.strip_prefix(['"', '\'']).unwrap_or(tail);
    if tail.starts_with(['$', '{', '<', '%']) {
        return "";
    }
    let value = secret_run(tail);
    if tail[value.len()..].starts_with('(') {
        return "";
    }
    value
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

/// Long enough, mixed enough, and no placeholder: what a generated secret looks like.
fn is_secret(value: &str) -> bool {
    if value.len() < MIN_SECRET_CHARS {
        return false;
    }
    let mut seen = [false; 128];
    for byte in value.bytes() {
        seen[usize::from(byte & 0x7f)] = true;
    }
    let distinct = seen.iter().filter(|&&was| was).count();
    distinct >= 10
        && value.bytes().any(|byte| byte.is_ascii_digit())
        && value.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !is_placeholder(value)
}

/// A value of one repeated character, or with a word that marks a stand-in.
pub(super) fn is_placeholder(value: &str) -> bool {
    let first = value.bytes().next();
    let lower = value.to_ascii_lowercase();
    value.bytes().all(|byte| Some(byte) == first)
        || PLACEHOLDER_WORDS.iter().any(|word| lower.contains(word))
}

fn token_run(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|byte| !(is_word_byte(byte) || byte == b'-'))
        .unwrap_or(text.len());
    &text[..end]
}

fn secret_run(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|byte| {
            !(is_word_byte(byte) || matches!(byte, b'-' | b'.' | b'/' | b'+' | b'=' | b'~'))
        })
        .unwrap_or(text.len());
    &text[..end]
}

fn ends_with_ignoring_case(name: &str, ending: &str) -> bool {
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

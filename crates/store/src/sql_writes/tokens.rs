//! The tokens of a statement's text: words, quoted identifiers and punctuation, with comments,
//! literals and dollar quotes read as SQL reads them.

/// One token of SQL text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Token<'a> {
    /// An unquoted word: a keyword or an identifier, as written.
    Word(&'a str),
    /// A quoted identifier, its quotes taken off.
    Quoted(String),
    /// `.`, `,`, `(`, `)`, `;` or `*`.
    Punct(char),
    /// A literal, a parameter, a number or an operator.
    Other,
}

impl Token<'_> {
    /// Whether it is the unquoted word `keyword`, in any case.
    pub(super) fn is(&self, keyword: &str) -> bool {
        matches!(self, Token::Word(word) if word.eq_ignore_ascii_case(keyword))
    }

    pub(super) fn is_name(&self) -> bool {
        matches!(self, Token::Word(_) | Token::Quoted(_))
    }
}

/// The tokens of `text`, or `None` if something in it is left open.
pub(super) fn tokens(text: &str) -> Option<Vec<Token<'_>>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        at = match byte {
            b'-' if bytes.get(at + 1) == Some(&b'-') => text[at..]
                .find('\n')
                .map_or(bytes.len(), |end| at + end + 1),
            b'/' if bytes.get(at + 1) == Some(&b'*') => block_comment_end(bytes, at)?,
            b'\'' => {
                found.push(Token::Other);
                literal_end(bytes, at, Literal::Standard)?
            }
            b'"' | b'`' => {
                let (name, end) = quoted(text, at, byte)?;
                found.push(Token::Quoted(name));
                end
            }
            b'$' => {
                found.push(Token::Other);
                dollar_end(text, at)?
            }
            b'.' | b',' | b'(' | b')' | b';' | b'*' => {
                found.push(Token::Punct(char::from(byte)));
                at + 1
            }
            _ if byte.is_ascii_alphabetic() || byte == b'_' || !byte.is_ascii() => {
                let end = word_end(bytes, at);
                let word = &text[at..end];
                // `E'…'`: a literal whose backslashes escape (PostgreSQL).
                if word.eq_ignore_ascii_case("e") && bytes.get(end) == Some(&b'\'') {
                    found.push(Token::Other);
                    literal_end(bytes, end, Literal::Escaped)?
                } else {
                    found.push(Token::Word(word));
                    end
                }
            }
            _ if byte.is_ascii_whitespace() => at + 1,
            _ => {
                found.push(Token::Other);
                at + 1
            }
        };
    }
    Some(found)
}

/// Where a word that starts at `start` ends.
fn word_end(bytes: &[u8], start: usize) -> usize {
    bytes[start..]
        .iter()
        .position(|byte| {
            !(byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'$' || !byte.is_ascii())
        })
        .map_or(bytes.len(), |length| start + length)
}

/// Where a `/* … */` comment that starts at `start` ends; nested ones count, as
/// PostgreSQL counts them.
fn block_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    let mut at = start;
    while at + 1 < bytes.len() {
        match (bytes[at], bytes[at + 1]) {
            (b'/', b'*') => {
                depth += 1;
                at += 2;
            }
            (b'*', b'/') => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
    None
}

/// How a `'…'` literal is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Literal {
    /// `'…'`: `''` is a quote in it.
    Standard,
    /// `E'…'`: `\'` is a quote in it too, and `\\` a backslash.
    Escaped,
}

/// Where a `'…'` literal of `kind` that starts at `start` ends.
fn literal_end(bytes: &[u8], start: usize, kind: Literal) -> Option<usize> {
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if kind == Literal::Escaped => at += 2,
            b'\'' if bytes.get(at + 1) == Some(&b'\'') => at += 2,
            b'\'' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

/// A quoted identifier that starts at `start` with `quote`, and where it ends.
fn quoted(text: &str, start: usize, quote: u8) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut name = String::new();
    let mut from = start + 1;
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == quote {
            name.push_str(&text[from..at]);
            if bytes.get(at + 1) == Some(&quote) {
                name.push(char::from(quote));
                at += 2;
                from = at;
                continue;
            }
            return Some((name, at + 1));
        }
        at += 1;
    }
    None
}

/// Where what starts with `$` at `start` ends: a parameter (`$1`), a dollar-quoted
/// literal (`$$…$$`, `$tag$…$tag$`), or a lone `$`.
fn dollar_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let rest = &bytes[start + 1..];
    if rest.first().is_some_and(u8::is_ascii_digit) {
        return Some(start + 1 + rest.iter().take_while(|byte| byte.is_ascii_digit()).count());
    }
    let tag_length = rest
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
        .count();
    if rest.get(tag_length) != Some(&b'$') {
        return Some(start + 1);
    }
    let tag = &text[start..start + tag_length + 2];
    let body = start + tag.len();
    text[body..].find(tag).map(|end| body + end + tag.len())
}

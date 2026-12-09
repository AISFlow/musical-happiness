//! The words of a formula: numbers, texts, names and marks, each with where it starts.

use super::{FormulaError, FormulaErrorKind};

/// One word of a formula.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    /// A number as written, `12` or `3.5`.
    Number(f64),
    /// A text between double quotes, its escapes undone.
    Text(String),
    /// A name: a function, `true`, `false`, `and`, `or`, `not`.
    Name(String),
    /// `(`.
    Open,
    /// `)`.
    Close,
    /// `,`.
    Comma,
    /// `+`.
    Plus,
    /// `-`.
    Minus,
    /// `*`.
    Star,
    /// `/`.
    Slash,
    /// `%`.
    Percent,
    /// `==`.
    Equal,
    /// `!=`.
    NotEqual,
    /// `<`.
    Less,
    /// `<=`.
    LessOrEqual,
    /// `>`.
    Greater,
    /// `>=`.
    GreaterOrEqual,
    /// `&&`, the same as `and`.
    AndMark,
    /// `||`, the same as `or`.
    OrMark,
    /// `!`, the same as `not`.
    NotMark,
}

/// A word and the character it starts at, counted from 0.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Spanned {
    pub(super) token: Token,
    pub(super) at: usize,
    /// The characters it takes in the text.
    pub(super) len: usize,
}

/// Cuts `text` into its words.
///
/// # Errors
///
/// Returns [`FormulaErrorKind::Syntax`] at the first character no word starts with, at
/// a text without its closing quote, and at a number that is no finite one.
pub(super) fn tokens(text: &str) -> Result<Vec<Spanned>, FormulaError> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&first) = chars.get(at) {
        if first.is_whitespace() {
            at += 1;
            continue;
        }
        let (token, len) = if first.is_ascii_digit() || first == '.' {
            number(&chars, at)?
        } else if first == '"' {
            quoted(&chars, at)?
        } else if first.is_ascii_alphabetic() || first == '_' {
            let len = chars[at..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == '_')
                .count();
            (Token::Name(chars[at..at + len].iter().collect()), len)
        } else {
            mark(&chars, at)?
        };
        out.push(Spanned { token, at, len });
        at += len;
    }
    Ok(out)
}

/// The number that starts at `at`: digits, with a point and digits after it.
fn number(chars: &[char], at: usize) -> Result<(Token, usize), FormulaError> {
    let digits = |from: usize| {
        chars.get(from..).map_or(0, |rest| {
            rest.iter().take_while(|c| c.is_ascii_digit()).count()
        })
    };
    let whole = digits(at);
    let mut len = whole;
    if chars.get(at + len) == Some(&'.') {
        let fraction = digits(at + len + 1);
        if fraction == 0 {
            return Err(FormulaError::at(
                FormulaErrorKind::Syntax,
                at,
                "a number has digits after its point",
            ));
        }
        len += 1 + fraction;
    }
    if whole == 0 && len == 0 {
        return Err(FormulaError::at(
            FormulaErrorKind::Syntax,
            at,
            "a number starts with a digit",
        ));
    }
    let written: String = chars[at..at + len].iter().collect();
    match written.parse::<f64>() {
        Ok(number) if number.is_finite() => Ok((Token::Number(number), len)),
        _ => Err(FormulaError::at(
            FormulaErrorKind::Syntax,
            at,
            "the number is too large",
        )),
    }
}

/// The text between the double quote at `at` and the next one not after a backslash:
/// `\"` is a quote and `\\` a backslash in it.
fn quoted(chars: &[char], at: usize) -> Result<(Token, usize), FormulaError> {
    let mut text = String::new();
    let mut index = at + 1;
    loop {
        match chars.get(index) {
            None => {
                return Err(FormulaError::at(
                    FormulaErrorKind::Syntax,
                    at,
                    "a text is closed by a double quote",
                ));
            }
            Some('"') => return Ok((Token::Text(text), index + 1 - at)),
            Some('\\') => match chars.get(index + 1) {
                Some(escaped @ ('"' | '\\')) => {
                    text.push(*escaped);
                    index += 2;
                }
                _ => {
                    return Err(FormulaError::at(
                        FormulaErrorKind::Syntax,
                        index,
                        "a backslash in a text is followed by \" or \\",
                    ));
                }
            },
            Some(other) => {
                text.push(*other);
                index += 1;
            }
        }
    }
}

/// The mark that starts at `at`.
fn mark(chars: &[char], at: usize) -> Result<(Token, usize), FormulaError> {
    let next = chars.get(at + 1).copied();
    let pair = |token: Token| Ok((token, 2));
    let one = |token: Token| Ok((token, 1));
    match (chars[at], next) {
        ('=', Some('=')) => pair(Token::Equal),
        ('!', Some('=')) => pair(Token::NotEqual),
        ('<', Some('=')) => pair(Token::LessOrEqual),
        ('>', Some('=')) => pair(Token::GreaterOrEqual),
        ('&', Some('&')) => pair(Token::AndMark),
        ('|', Some('|')) => pair(Token::OrMark),
        ('<', _) => one(Token::Less),
        ('>', _) => one(Token::Greater),
        ('!', _) => one(Token::NotMark),
        ('(', _) => one(Token::Open),
        (')', _) => one(Token::Close),
        (',', _) => one(Token::Comma),
        ('+', _) => one(Token::Plus),
        ('-', _) => one(Token::Minus),
        ('*', _) => one(Token::Star),
        ('/', _) => one(Token::Slash),
        ('%', _) => one(Token::Percent),
        (other, _) => Err(FormulaError::at(
            FormulaErrorKind::Syntax,
            at,
            format!("a formula has no {other:?}"),
        )),
    }
}

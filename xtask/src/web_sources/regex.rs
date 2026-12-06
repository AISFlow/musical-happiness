//! The reader of what a `/` in a script is: a division, or the start of a regular
//! expression, from the code read before it ([`Before`]); and where a regular
//! expression ends ([`regex_end`]).

/// The keywords after which a `/` starts a regular expression, not a division. `of` is
/// not one, for it is also a variable's name (`of / 2`): only the `of` that ends the
/// target of a `for … of` header is ([`Before::opens_regex`]). `await` and `yield` are
/// reserved in the modules of `src`.
const REGEX_AFTER: [&str; 13] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "do",
    "else",
    "yield",
    "await",
];

/// The words that declare the target of a `for` header: a name after one of them is the
/// name declared (`for (const of of xs)`), not a whole target.
const DECLARATIONS: [&str; 4] = ["const", "let", "var", "using"];

/// Whether a `/` after `last` starts a regular expression rather than divides.
fn starts_expression(last: u8) -> bool {
    !(last.is_ascii_alphanumeric()
        || matches!(last, b')' | b']' | b'}' | b'_' | b'$' | b'\'' | b'"' | b'`'))
}

/// Whether `byte` is of a name: ASCII letters and digits, `_`, `$`, and every byte of
/// a character beyond ASCII (`값`).
pub(super) fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || !byte.is_ascii()
}

/// What the code read so far says of a `/` that comes next, read forward with it, so
/// that a string, a comment or a template is never taken for code.
#[derive(Default)]
pub(super) struct Before {
    /// The last byte of code: not of white space or a comment; 0 before any, where a
    /// `/` starts an expression as after an operator.
    last: u8,
    /// The word the code ends with, if it ends with one.
    word: Option<Word>,
    /// Whether that word is `for`, or `await` after one: a `(` next opens its header.
    for_next: bool,
    /// How many brackets are open: parentheses, square brackets and braces.
    depth: usize,
    /// The `for (…)` headers open, the innermost last.
    headers: Vec<Header>,
}

/// A word of the code: where it is, whether a `.` comes before it (a property,
/// `x.in`), and whether it is the `of` that ends the target of a `for … of` header.
struct Word {
    start: usize,
    end: usize,
    after_dot: bool,
    ends_target: bool,
}

/// A `for (…)` header that is open.
struct Header {
    /// The depth of brackets inside its parenthesis: what is at this depth is the
    /// header's own, not of a function, an object or an array inside it.
    depth: usize,
    part: Part,
}

/// Where a header is read: in its target, or past it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The name, pattern or expression it binds or assigns, which an `of` or an `in`
    /// after it ends.
    Target,
    /// What a `for … of` or a `for … in` goes over, or the rest of a counting `for` after
    /// its first `;`: an `of` here is a variable's name.
    Past,
}

impl Before {
    /// The word of the code from `start` to `end`.
    pub(super) fn word(&mut self, bytes: &[u8], start: usize, end: usize) {
        let text = &bytes[start..end];
        let after_dot = self.last == b'.';
        let ends_target = !after_dot
            && (text == b"of" || text == b"in")
            && self.after_target(bytes)
            && self.header_here().is_some_and(|header| {
                let target = header.part == Part::Target;
                header.part = Part::Past;
                target
            });
        self.for_next = !after_dot && (text == b"for" || text == b"await" && self.for_next);
        self.word = Some(Word {
            start,
            end,
            after_dot,
            ends_target: ends_target && text == b"of",
        });
        self.last = bytes[end - 1];
    }

    /// Whether the code read ends with a whole target of a header: a name that does not
    /// declare one (a property is none, `x.const`), or a pattern or an expression in
    /// brackets (`(x)`, `[x]`, `{x}`).
    fn after_target(&self, bytes: &[u8]) -> bool {
        match &self.word {
            Some(word) => {
                word.after_dot
                    || !DECLARATIONS
                        .iter()
                        .any(|keyword| keyword.as_bytes() == &bytes[word.start..word.end])
            }
            None => matches!(self.last, b')' | b']' | b'}'),
        }
    }

    /// The innermost header open, if the code read is at its own depth.
    fn header_here(&mut self) -> Option<&mut Header> {
        let depth = self.depth;
        self.headers
            .last_mut()
            .filter(|header| header.depth == depth)
    }

    /// A byte of code that is neither a name's nor white space.
    pub(super) fn punct(&mut self, byte: u8) {
        match byte {
            b'(' | b'[' | b'{' => {
                self.depth += 1;
                if byte == b'(' && self.for_next {
                    self.headers.push(Header {
                        depth: self.depth,
                        part: Part::Target,
                    });
                }
            }
            b')' | b']' | b'}' => {
                if self.header_here().is_some() {
                    self.headers.pop();
                }
                self.depth = self.depth.saturating_sub(1);
            }
            b';' => {
                if let Some(header) = self.header_here() {
                    header.part = Part::Past;
                }
            }
            _ => {}
        }
        self.word = None;
        self.for_next = false;
        self.last = byte;
    }

    /// Whether a `/` next starts a regular expression rather than divides: after a
    /// word, only after one of [`REGEX_AFTER`] that is no property, or after the `of`
    /// that ends the target of a `for … of` header: the first at the header's own depth,
    /// after a whole target and before any `;` there (`for (let i = of / 2; …)` and
    /// `for (const x of of / 2 ? a : b)` divide).
    pub(super) fn opens_regex(&self, bytes: &[u8]) -> bool {
        let Some(word) = &self.word else {
            return starts_expression(self.last);
        };
        let text = &bytes[word.start..word.end];
        word.ends_target
            || !word.after_dot && REGEX_AFTER.iter().any(|keyword| keyword.as_bytes() == text)
    }
}

/// Where a regular expression that starts at `at` ends: after its flags.
pub(super) fn regex_end(bytes: &[u8], at: usize) -> usize {
    let mut next = at + 1;
    let mut in_class = false;
    while let Some(&byte) = bytes.get(next) {
        match byte {
            b'\\' => next += 2,
            b'\n' => return next,
            b'[' => {
                in_class = true;
                next += 1;
            }
            b']' => {
                in_class = false;
                next += 1;
            }
            b'/' if !in_class => {
                next += 1;
                while bytes.get(next).is_some_and(u8::is_ascii_alphabetic) {
                    next += 1;
                }
                return next;
            }
            _ => next += 1,
        }
    }
    bytes.len()
}

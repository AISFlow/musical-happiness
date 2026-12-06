//! How the guard reads a regular expression of the web app: whether a branch of it may
//! open a tag ([`opens_tag`]), read from what a `<` it begins with is followed by.

use std::cell::Cell;
use std::iter;

/// How many steps the reading of one regular expression may take, each a branch or what
/// follows a `<` read: the web app's own take at most a few dozen. A group read on with
/// what follows it, and read again where it repeats, makes the steps grow with the
/// product of the groups (`(((a)+)+)+`); past the budget the reader stops, and the
/// expression is refused as too complex to tell it opens no tag.
const STEPS: u32 = 4_096;

/// The steps left to the reading of one regular expression.
pub(super) struct Budget {
    left: Cell<u32>,
    spent: Cell<bool>,
}

impl Budget {
    pub(super) fn new() -> Self {
        Self {
            left: Cell::new(STEPS),
            spent: Cell::new(false),
        }
    }

    /// Takes a step: false, the budget spent, when none is left.
    fn step(&self) -> bool {
        let Some(left) = self.left.get().checked_sub(1) else {
            self.spent.set(true);
            return false;
        };
        self.left.set(left);
        true
    }

    /// Whether the reading ran out of steps, and gave the answer that refuses.
    pub(super) fn spent(&self) -> bool {
        self.spent.get()
    }
}

/// Whether a branch of a regular expression may open a tag: it begins (after `^`) with a
/// `<` (or `\<`) that is not known to go on as text ([`after_is_text`]), or with a group
/// or a lookaround one of whose branches does, read on with what follows it ([`read_on`]):
/// `(<)script` and `(?<=<)script` are `<script`. A lookaround takes nothing, so what
/// follows it begins the match as well (`(?=\S)<a`), and a negative one matches no `<`
/// and is passed over. A group it cannot read may open one, and so may a branch read
/// past the `budget`.
pub(super) fn opens_tag(branch: &str, budget: &Budget) -> bool {
    if !budget.step() {
        return true;
    }
    let branch = branch.strip_prefix('^').unwrap_or(branch);
    if let Some(after) = branch
        .strip_prefix('<')
        .or_else(|| branch.strip_prefix("\\<"))
    {
        return !after_is_text(after, budget);
    }
    let Some(opened) = branch.strip_prefix('(') else {
        return false;
    };
    match group(opened) {
        None => true,
        Some((Group::Negative, _, after)) => opens_tag(after, budget),
        Some((Group::Inside, inside, after)) => {
            read_on(inside, after, budget, opens_tag).any(|opens| opens)
        }
        Some((Group::Ahead | Group::Behind, inside, after)) => {
            read_on(inside, after, budget, opens_tag).any(|opens| opens)
                || opens_tag(past_quantifier(after), budget)
        }
    }
}

/// What `say` says of each way a group may begin what a branch matches: each of its
/// branches read on with what follows the group, past its quantifier (`(<=)+x` begins as
/// `<=x`); where the group repeats, each read on with the group once more (`(<|\w)+` as
/// `<(?:<|\w)`); and what follows alone where the group may match nothing (`(=)?x`).
fn read_on<'a>(
    inside: &'a str,
    after: &'a str,
    budget: &'a Budget,
    say: fn(&str, &Budget) -> bool,
) -> impl Iterator<Item = bool> + 'a {
    let again = repeats(after);
    let (may_skip, after) = quantifier(after).unwrap_or((false, after));
    branches(inside)
        .into_iter()
        .flat_map(move |inner| {
            let more = again.then(|| say(&format!("{inner}(?:{inside}){after}"), budget));
            iter::once(say(&format!("{inner}{after}"), budget)).chain(more)
        })
        .chain(may_skip.then(|| say(after, budget)))
}

/// Whether a quantifier at the start of `rest` lets what it follows match more than once
/// (`+`, `*`, `{2}`, `{1,}`), not `?`, `{1}` or `{0,1}`.
fn repeats(rest: &str) -> bool {
    match rest.chars().next() {
        Some('*' | '+') => true,
        Some('{') => rest[1..].split_once('}').is_some_and(|(counts, _)| {
            let most = counts.rsplit(',').next().unwrap_or(counts);
            !matches!(most.parse::<u32>(), Ok(0 | 1))
        }),
        _ => false,
    }
}

/// What a group of a regular expression matches of what is inside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    /// It, in its place: a group, named or not.
    Inside,
    /// It, ahead, without taking it: a lookahead (`(?=…)`).
    Ahead,
    /// It, behind: a lookbehind (`(?<=…)`).
    Behind,
    /// None of it: a negative lookahead or lookbehind (`(?!…)`, `(?<!…)`).
    Negative,
}

/// A group that a branch opens, given what follows its `(`: what it matches, what is
/// inside it, and what follows its `)` (unclosed, it runs to the end). None for a `(?` it
/// cannot read.
fn group(opened: &str) -> Option<(Group, &str, &str)> {
    let (group, inside) = match opened.strip_prefix('?') {
        None => (Group::Inside, opened),
        Some(asked) => {
            let kinds = [
                ("=", Group::Ahead),
                ("!", Group::Negative),
                ("<=", Group::Behind),
                ("<!", Group::Negative),
            ];
            if let Some((inside, group)) = kinds
                .into_iter()
                .find_map(|(opener, group)| Some((asked.strip_prefix(opener)?, group)))
            {
                (group, inside)
            } else if let Some(named) = asked.strip_prefix('<') {
                (Group::Inside, named.split_once('>')?.1)
            } else {
                // `(?:…)`, and with modifiers `(?i:…)`, `(?-i:…)`.
                let (modifiers, inside) = asked.split_once(':')?;
                let known = modifiers
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == '-');
                (Group::Inside, known.then_some(inside)?)
            }
        }
    };
    let (mut depth, mut class, mut escaped) = (0_usize, false, false);
    for (at, c) in inside.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '(' if !class => depth += 1,
            ')' if !class && depth == 0 => return Some((group, &inside[..at], &inside[at + 1..])),
            ')' if !class => depth -= 1,
            _ => {}
        }
    }
    Some((group, inside, ""))
}

/// The branches of a regular expression: its body split at each `|` outside a class, a
/// group and an escape (`<$|<a` is `<$` and `<a`).
pub(super) fn branches(body: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let (mut from, mut depth, mut class, mut escaped) = (0, 0_usize, false, false);
    for (at, c) in body.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => class = true,
            ']' => class = false,
            '(' if !class => depth += 1,
            ')' if !class => depth = depth.saturating_sub(1),
            '|' if !class && depth == 0 => {
                found.push(&body[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    found.push(&body[from..]);
    found
}

/// The characters that may begin a tag, a comment, a declaration or a processing
/// instruction after a `<` besides a letter: `</a`, `<!--`, `<?xml`, and the `_` and `:`
/// an XML name may begin with.
const TAG_SIGNS: [char; 5] = ['/', '!', '?', '_', ':'];

/// The characters of a regular expression that stand for more than themselves outside a
/// class (`$` ends the text, `|` its branch).
const REGEX_SIGNS: [char; 14] = [
    '.', '(', ')', '[', ']', '{', '}', '*', '+', '?', '^', '$', '|', '\\',
];

/// Whether a character is text that no tag begins with: a digit, a space, or a sign other
/// than [`TAG_SIGNS`] (`=`, `<`, `-`, `&`).
fn is_text(c: char) -> bool {
    c.is_ascii_digit() || c == ' ' || (c.is_ascii_punctuation() && !TAG_SIGNS.contains(&c))
}

/// Whether what a branch of a regular expression matches after a `<` is known to be text,
/// not the start of a tag: nothing more (the branch or the pattern ends, or `$`), or a
/// first character that [`is_text`]: a sign or a digit (`=`, `<`, `-`, `\d`, `\.`), or a
/// class of them (`[=>]`, `[0-9]`). White space first (` `, `\s`, or a class that may match
/// a space, `[\s\d]`, with its quantifier) is passed over, and so is a first character a
/// quantifier may leave out (`=?`, `\d*`). Any other start, read or not, may open a tag
/// and is not text: a letter or a sign of [`TAG_SIGNS`], any character (`.`), a group or a
/// lookahead with a branch that is not text (`(=|a)`), a lookbehind, a quantifier of the
/// `<` itself (`<+div`), an escape that is not a digit's class, a space or a sign (`\b`,
/// `\t`, `\k<n>`, and `\1`, which refers back to a group and may match nothing), a class
/// that leaves characters out, or whose members or ranges hold one that is not text
/// (`[ -~]`). Read past the `budget`, it is not known to be text.
fn after_is_text(after: &str, budget: &Budget) -> bool {
    if !budget.step() {
        return false;
    }
    let mut rest = after;
    loop {
        rest = past_spaces(rest);
        let mut chars = rest.chars();
        let after_first = match chars.next() {
            None | Some('$') => return true,
            Some('\\') => match chars.next() {
                Some(escaped)
                    if escaped == 'd'
                        || (escaped != 's' && !escaped.is_ascii_digit() && is_text(escaped)) =>
                {
                    chars.as_str()
                }
                _ => return false,
            },
            Some('[') => match class_of_text(chars.as_str()) {
                // A space it may match is passed over, as ` ` is: what follows is read.
                Some((true, after_class)) => {
                    return after_is_text(past_quantifier(after_class), budget);
                }
                Some((false, after_class)) => after_class,
                None => return false,
            },
            // Each branch of a group, or of a lookahead, read on: `(-?\d+)` is text.
            Some('(') => {
                return match group(chars.as_str()) {
                    Some((Group::Inside | Group::Ahead, inside, after)) => {
                        read_on(inside, after, budget, after_is_text).all(|text| text)
                    }
                    // What a lookbehind or a negative lookaround leaves next is not known.
                    _ => false,
                };
            }
            Some(first) if is_text(first) && !REGEX_SIGNS.contains(&first) => chars.as_str(),
            Some(_) => return false,
        };
        match quantifier(after_first) {
            // Matched at least once: the `<` is followed by text, whatever comes next.
            None | Some((false, _)) => return true,
            Some((true, after_quantifier)) => rest = after_quantifier,
        }
    }
}

/// What a regular expression matches after the white space it begins with, each space
/// (` `, `\s`) with its quantifier.
fn past_spaces(mut rest: &str) -> &str {
    while let Some(after) = rest.strip_prefix(' ').or_else(|| rest.strip_prefix("\\s")) {
        rest = past_quantifier(after);
    }
    rest
}

/// What follows the quantifier a regular expression begins with, or all of it if it has
/// none.
fn past_quantifier(rest: &str) -> &str {
    quantifier(rest).map_or(rest, |(_, after)| after)
}

/// The quantifier a regular expression begins with, if any: whether it may match none
/// (`?`, `*`, `{0,2}`), and what follows it, its `?` of laziness included.
fn quantifier(rest: &str) -> Option<(bool, &str)> {
    let (none, after) = match rest.chars().next()? {
        '?' | '*' => (true, &rest[1..]),
        '+' => (false, &rest[1..]),
        '{' => {
            let close = rest.find('}')?;
            let counts = &rest[1..close];
            let least = counts.split(',').next()?;
            if least.is_empty() || !least.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (least.bytes().all(|b| b == b'0'), &rest[close + 1..])
        }
        _ => return None,
    };
    Some((none, after.strip_prefix('?').unwrap_or(after)))
}

/// What follows a class of a regular expression, read from after its `[`, when every
/// member is text ([`is_text`]), and whether it may match a space. A member is a
/// character, an escape of a digit's or a space's class or of a sign (`\d`, `\s`, `\-`),
/// or a range whose every character is text (`[0-9]`, not `[#-@]`). None for a class that
/// leaves characters out (`[^>]`), holds anything else, a class escape before a `-`
/// (`[\d-a]` is `\d`, `-` and `a`), or is not closed.
fn class_of_text(class: &str) -> Option<(bool, &str)> {
    if class.starts_with('^') {
        return None;
    }
    let mut spaces = false;
    let mut chars = class.char_indices();
    while let Some((at, member)) = chars.next() {
        let (low, many) = match member {
            ']' => return Some((spaces, &class[at + 1..])),
            '\\' => match chars.next()? {
                (_, escaped @ ('d' | 's')) => (escaped, true),
                (_, escaped) if is_text(escaped) => (escaped, false),
                _ => return None,
            },
            _ if is_text(member) => (member, false),
            _ => return None,
        };
        spaces |= if many { low == 's' } else { low == ' ' };
        // A range: its end is the character after the `-`, unless the `-` closes the class.
        let mut ahead = chars.clone();
        if let (Some((_, '-')), Some((_, high))) = (ahead.next(), ahead.next())
            && high != ']'
        {
            if many || high == '\\' || !(low..=high).all(is_text) {
                return None;
            }
            spaces |= (low..=high).contains(&' ');
            chars = ahead;
        }
    }
    None
}

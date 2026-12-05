//! `cargo xtask check`, in the step "layers": markup escaped or parsed by hand.
//!
//! A chain of `replace` calls that swaps `&`, `<`, `>` or quotes for entities is an
//! escaper written again, one character short of the last one that was; a regular
//! expression run over HTML or XML is a parser that the first nested tag breaks. The
//! guard refuses, in the production code of Rust ([`crate::production`]) and of the web
//! app ([`crate::web_sources`]):
//!
//! * a chain of two or more `replace`, `replacen` or `replaceAll` calls where one
//!   replaces a markup character ([`is_markup`]) with an escape (`&…;`, `\<`, `%3C`),
//!   or reads or writes an entity;
//! * in the web app, a regular expression that may match a tag: one with a branch that
//!   opens with `<` and is not known to go on as text ([`after_is_text`]: `/<body[^>]*>/`
//!   and `/<+div/` are refused, `/</g` and `/<=/` pass). What it cannot read refuses.

use anyhow::Result;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;
use crate::web_sources::{self, WebSource};

pub(crate) const GUARD: Guard = Guard {
    name: "markup escaped or parsed by hand",
    switch: Switch::On,
    fix: "escape with one shared escaper (Rust: `quick_xml::escape`; the web: the DOM or \
          the module that owns the format) and parse markup with a parser (`DOMParser`, \
          the editor's schema), not regular expressions",
};

/// The characters that markup gives a meaning.
const MARKUP: [char; 5] = ['&', '<', '>', '"', '\''];

/// The names of the calls that replace text.
const REPLACES: [&str; 3] = ["replace", "replacen", "replaceAll"];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let rust = workspace.rust()?;
    let web = workspace.web()?;
    let mut places: Vec<Place> = rust.iter().flat_map(rust_places).collect();
    places.extend(web.iter().flat_map(web_places));
    Ok((
        format!("{} Rust and {} web sources", rust.len(), web.len()),
        places,
    ))
}

/// Whether the text of a literal is a markup character, a class of them, or holds an
/// entity (`&lt;`, `&#39;`).
pub(crate) fn is_markup(text: &str) -> bool {
    let class = text
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(text);
    let mut characters = class.chars().filter(|c| *c != '\\').peekable();
    let one_or_class = characters.peek().is_some() && characters.all(|c| MARKUP.contains(&c));
    one_or_class || holds_entity(text)
}

/// Whether one link of a chain escapes markup: it replaces a markup character with an
/// escape, or reads or writes an entity.
fn escapes(pattern: &str, with: &str) -> bool {
    let escape = with.starts_with('&') || with.starts_with('\\') || with.starts_with('%');
    (is_markup(pattern) && escape) || holds_entity(pattern) || holds_entity(with)
}

fn holds_entity(text: &str) -> bool {
    text.match_indices('&').any(|(at, _)| {
        let rest = &text[at + 1..];
        let name = rest.strip_prefix('#').unwrap_or(rest);
        let length = name.chars().take_while(char::is_ascii_alphanumeric).count();
        length > 0 && name[length..].starts_with(';')
    })
}

/// The chains of a Rust source that escape markup by hand.
pub(crate) fn rust_places(source: &Source) -> Vec<Place> {
    let mut finder = Chains::default();
    finder.visit_file(&source.syntax);
    finder
        .lines
        .into_iter()
        .map(|line| {
            Place::new(
                &source.file,
                line,
                "markup escaped by a chain of replace calls",
            )
        })
        .collect()
}

#[derive(Default)]
struct Chains {
    lines: Vec<usize>,
}

impl Chains {
    /// The calls of a chain of replaces that ends at `call`, from the last.
    fn chain(call: &syn::ExprMethodCall) -> Vec<&syn::ExprMethodCall> {
        let mut chain = vec![call];
        let mut receiver = &*call.receiver;
        while let syn::Expr::MethodCall(inner) = receiver {
            if !REPLACES.iter().any(|name| inner.method == name) {
                break;
            }
            chain.push(inner);
            receiver = &inner.receiver;
        }
        chain
    }

    fn literal(argument: &syn::Expr) -> Option<String> {
        match argument {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) => Some(text.value()),
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Char(c),
                ..
            }) => Some(c.value().to_string()),
            _ => None,
        }
    }
}

impl<'ast> Visit<'ast> for Chains {
    fn visit_macro(&mut self, called: &'ast syn::Macro) {
        // `format!`, `write!`, `vec!`: arguments that are expressions are read as such.
        let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        if let Ok(arguments) = called.parse_body_with(parser) {
            for argument in &arguments {
                self.visit_expr(argument);
            }
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let is_replace = REPLACES.iter().any(|name| call.method == name);
        let outer_is_last = is_replace;
        if outer_is_last {
            let chain = Self::chain(call);
            let markup = chain.iter().any(|link| {
                let mut arguments = link.args.iter();
                let pattern = arguments.next().and_then(Self::literal).unwrap_or_default();
                let with = arguments.next().and_then(Self::literal).unwrap_or_default();
                escapes(&pattern, &with)
            });
            if chain.len() >= 2 && markup {
                self.lines.push(chain[chain.len() - 1].span().start().line);
                // The links of this chain are not chains of their own.
                let first = chain[chain.len() - 1];
                visit::visit_expr(self, &first.receiver);
                for link in &chain {
                    for argument in &link.args {
                        visit::visit_expr(self, argument);
                    }
                }
                return;
            }
        }
        visit::visit_expr_method_call(self, call);
    }
}

/// The chains and the regular expressions of a web source that handle markup by hand.
pub(crate) fn web_places(source: &WebSource) -> Vec<Place> {
    let mut places = Vec::new();
    for (first_line, script) in source.scripts() {
        let lexed = web_sources::lex(script);
        for (at, what) in web_findings(script, &lexed.masked, &lexed.regexes) {
            let line = first_line + web_sources::line_of(script, at) - 1;
            places.push(Place::new(&source.file, line, what));
        }
    }
    places
}

/// Where a script handles markup by hand: the byte and what is there.
fn web_findings(
    script: &str,
    masked: &str,
    regexes: &[(usize, usize)],
) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(call) = next_replace(masked, at) {
        let mut links = 0;
        let mut markup = false;
        let mut next = Some(call);
        let mut end = call;
        while let Some((open, close)) = next.and_then(|start| arguments(masked, start)) {
            links += 1;
            // The commas of the code: those inside literals are blanked in the mask.
            let comma = masked[open + 1..close]
                .find(',')
                .map_or(close, |at| open + 1 + at);
            let pattern = literal_text(&script[open + 1..comma]);
            let with = literal_text(script.get(comma + 1..close).unwrap_or(""));
            markup |= escapes(pattern, with);
            end = close + 1;
            let after = &masked[end..];
            let skipped = after.len() - after.trim_start().len();
            next = next_replace(masked, end + skipped).filter(|start| *start == end + skipped);
        }
        if links >= 2 && markup {
            found.push((call, "markup escaped by a chain of replace calls"));
        }
        at = end.max(call + 1);
    }
    for &(start, end) in regexes {
        let literal = &script[start..end];
        let body = literal
            .rfind('/')
            .filter(|close| *close > 0)
            .map_or("", |close| &literal[1..close]);
        let tag = branches(body).into_iter().any(|branch| {
            let branch = branch.strip_prefix('^').unwrap_or(branch);
            // `\<` is the same `<`.
            branch
                .strip_prefix('<')
                .or_else(|| branch.strip_prefix("\\<"))
                .is_some_and(|after| !after_is_text(after))
        });
        if tag {
            found.push((start, "a regular expression reads markup"));
        }
    }
    found
}

/// The branches of a regular expression: its body split at each `|` outside a class, a
/// group and an escape (`<$|<a` is `<$` and `<a`).
fn branches(body: &str) -> Vec<&str> {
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
/// class of them (`[=>]`, `[0-9]`). White space first (` `, `\s`, with its quantifier) is
/// passed over, and so is a first character a quantifier may leave out (`=?`, `\d*`). Any
/// other start, read or not, may open a tag and is not text: a letter or a sign of
/// [`TAG_SIGNS`], any character (`.`), a group, a quantifier of the `<` itself (`<+div`), an
/// escape that is not a digit, a space or a sign (`\b`, `\t`, `\k<n>`), a class that leaves
/// characters out, or whose members or ranges hold one that is not text (`[ -~]`).
fn after_is_text(after: &str) -> bool {
    let mut rest = after;
    loop {
        rest = past_spaces(rest);
        let mut chars = rest.chars();
        let after_first = match chars.next() {
            None | Some('$') => return true,
            Some('\\') => match chars.next() {
                Some(escaped) if escaped == 'd' || (escaped != 's' && is_text(escaped)) => {
                    chars.as_str()
                }
                _ => return false,
            },
            Some('[') => match class_of_text(chars.as_str()) {
                Some(after_class) => after_class,
                None => return false,
            },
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
        rest = quantifier(after).map_or(after, |(_, after_quantifier)| after_quantifier);
    }
    rest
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
/// member is text ([`is_text`]): a character, an escape of a digit, a space or a sign
/// (`\d`, `\s`, `\-`), or a range whose every character is text (`[0-9]`, not `[#-@]`).
/// None for a class that leaves characters out (`[^>]`), holds anything else, or is not
/// closed.
fn class_of_text(class: &str) -> Option<&str> {
    if class.starts_with('^') {
        return None;
    }
    let mut chars = class.char_indices();
    while let Some((at, member)) = chars.next() {
        let low = match member {
            ']' => return Some(&class[at + 1..]),
            '\\' => {
                let (_, escaped) = chars.next()?;
                if escaped == 'd' || escaped == 's' || is_text(escaped) {
                    escaped
                } else {
                    return None;
                }
            }
            _ if is_text(member) => member,
            _ => return None,
        };
        // A range: its end is the character after the `-`, unless the `-` closes the class.
        let mut ahead = chars.clone();
        if let (Some((_, '-')), Some((_, high))) = (ahead.next(), ahead.next())
            && high != ']'
        {
            if high == '\\' || !(low..=high).all(is_text) {
                return None;
            }
            chars = ahead;
        }
    }
    None
}

/// The byte of the `.` of the next `.replace(`-like call from `from`.
fn next_replace(masked: &str, from: usize) -> Option<usize> {
    let rest = &masked[from..];
    REPLACES
        .iter()
        .filter_map(|name| {
            rest.match_indices(&format!(".{name}("))
                .next()
                .map(|(at, _)| from + at)
        })
        .min()
}

/// The parentheses of the call whose `.` is at `start`.
fn arguments(masked: &str, start: usize) -> Option<(usize, usize)> {
    let open = start + masked[start..].find('(')?;
    let mut depth = 0_usize;
    for (offset, byte) in masked[open..].bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open, open + offset));
                }
            }
            _ => {}
        }
    }
    None
}

/// The text inside a string or a regular expression: `'&'` and `/&/g` are `&`.
fn literal_text(argument: &str) -> &str {
    let argument = argument.trim();
    let quoted = ['\'', '"', '`']
        .iter()
        .find_map(|quote| argument.strip_prefix(*quote)?.strip_suffix(*quote));
    let regex = argument
        .strip_prefix('/')
        .and_then(|inner| inner.rfind('/').map(|end| &inner[..end]));
    quoted.or(regex).unwrap_or("")
}

#[cfg(test)]
mod tests;

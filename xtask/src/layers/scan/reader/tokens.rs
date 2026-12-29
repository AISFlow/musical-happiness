//! Paths among tokens that are not parsed, the input of a macro and the arguments of an
//! attribute, and the handles a file reaches for.

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};
use syn::ext::IdentExt as _;

use super::{Reader, Reference, Start, Target};

/// Whether a text among tokens may be a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Text {
    /// In the arguments of an attribute: `with = "a::b"`.
    MayBePath,
    /// In the input of a macro: a message, a format.
    IsText,
}

/// The words of the language that no path among tokens starts with: after one of them
/// a path begins (`as ::a::B`, `impl ::a::B`).
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "box", "break", "const", "continue", "do", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "macro", "match", "mod",
    "move", "mut", "pub", "ref", "return", "static", "struct", "trait", "true", "try", "type",
    "unsafe", "use", "where", "while", "yield",
];

impl Reader {
    /// Finds what reads like a path among tokens that are not parsed: the input of a
    /// macro, the arguments of an attribute.
    pub(super) fn read_tokens(&mut self, tokens: TokenStream, text: Text) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let mut at = 0;
        while let Some(tree) = trees.get(at) {
            let here = at;
            at += 1;
            match tree {
                TokenTree::Group(group) => self.read_tokens(group.stream(), text),
                TokenTree::Literal(literal) if text == Text::MayBePath => {
                    self.read_text(&literal.to_string(), literal.span().start().line);
                }
                TokenTree::Ident(first) if !KEYWORDS.contains(&first.to_string().as_str()) => {
                    let mut names = vec![first.unraw().to_string()];
                    let mut end = here;
                    while is_path_separator(&trees, end + 1)
                        && let Some(TokenTree::Ident(next)) = trees.get(end + 3)
                    {
                        names.push(next.unraw().to_string());
                        end += 3;
                    }
                    at = end + 1;
                    if is_member(&trees, here) {
                        continue;
                    }
                    // After `::` with no name before it: `::a::b`, and what goes on
                    // from `<T as Trait>::`, which leads to no layer.
                    let start = if here >= 2 && is_path_separator(&trees, here - 2) {
                        Start::Crates
                    } else {
                        Start::Scope
                    };
                    // `Vec::<T>::new`: one name after `>::` is no path of its own.
                    if start == Start::Crates && names.len() < 2 {
                        continue;
                    }
                    let line = first.span().start().line;
                    let after = trees
                        .get(end + 3)
                        .filter(|_| is_path_separator(&trees, end + 1));
                    match after {
                        // `use a::{b, c::d};` inside a macro.
                        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => {
                            self.read_used_tokens(start, &mut names, group.stream(), line);
                            at = end + 4;
                        }
                        Some(TokenTree::Punct(star)) if star.as_char() == '*' => {
                            names.push("*".to_owned());
                            self.record(start, &names, line, None);
                        }
                        // `use a;` and `use a as b;` inside a macro.
                        _ if is_ident(&trees, here.wrapping_sub(1), "use") => {
                            self.record_import(start, &names, line, None);
                        }
                        _ => self.record(start, &names, line, None),
                    }
                }
                TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// Reads the braces of a `use` among tokens: `prefix::{…}`.
    fn read_used_tokens(
        &mut self,
        start: Start,
        prefix: &mut Vec<String>,
        tokens: TokenStream,
        line: usize,
    ) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let is_comma =
            |tree: &TokenTree| matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ',');
        for item in trees.split(is_comma) {
            let depth = prefix.len();
            let mut alias = None;
            let mut nested = false;
            let mut tokens = item.iter();
            while let Some(tree) = tokens.next() {
                match tree {
                    TokenTree::Ident(word) if word == "as" => {
                        alias = tokens.next().map(ToString::to_string);
                    }
                    TokenTree::Ident(word) if word == "self" && prefix.len() == depth => {}
                    TokenTree::Ident(name) => prefix.push(name.unraw().to_string()),
                    TokenTree::Punct(star) if star.as_char() == '*' => prefix.push("*".to_owned()),
                    TokenTree::Group(group) => {
                        self.read_used_tokens(start, prefix, group.stream(), line);
                        nested = true;
                    }
                    TokenTree::Punct(_) | TokenTree::Literal(_) => {}
                }
            }
            if !nested && !item.is_empty() {
                let alias = alias
                    .or_else(|| prefix.last().cloned())
                    .filter(|name| name != "*" && name != "_");
                self.record(start, prefix, line, alias.as_deref());
            }
            prefix.truncate(depth);
        }
    }

    /// Notes the text of an attribute's argument if it is a path of two names or more.
    fn read_text(&mut self, literal: &str, line: usize) {
        let Some(text) = literal
            .strip_prefix('"')
            .and_then(|text| text.strip_suffix('"'))
        else {
            return;
        };
        let (start, text) = match text.strip_prefix("::") {
            Some(rest) => (Start::Crates, rest),
            None => (Start::Scope, text),
        };
        let names: Vec<String> = text.split("::").map(str::to_owned).collect();
        let is_name = |name: &String| {
            !name.is_empty()
                && !name.starts_with(|first: char| first.is_ascii_digit())
                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        };
        if names.len() >= 2 && names.iter().all(is_name) {
            self.record(start, &names, line, None);
        }
    }
}

fn is_ident(trees: &[TokenTree], at: usize, word: &str) -> bool {
    matches!(trees.get(at), Some(TokenTree::Ident(ident)) if ident == word)
}

fn is_punct(trees: &[TokenTree], at: usize, character: char) -> bool {
    matches!(trees.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == character)
}

/// Whether the two tokens from `at` are `::`.
fn is_path_separator(trees: &[TokenTree], at: usize) -> bool {
    matches!(trees.get(at), Some(TokenTree::Punct(punct))
        if punct.as_char() == ':' && punct.spacing() == Spacing::Joint)
        && is_punct(trees, at + 1, ':')
}

/// Whether the token at `at` comes after the dot of a member (`value.name`), which is
/// not the second dot of a range (`a..name`).
fn is_member(trees: &[TokenTree], at: usize) -> bool {
    at >= 1 && is_punct(trees, at - 1, '.') && !(at >= 2 && is_punct(trees, at - 2, '.'))
}

/// Finds `.name()` and `.name` for the names in `handles`, at any depth.
pub(in crate::layers::scan) fn read_handles(
    tokens: TokenStream,
    handles: &[&str],
    module: &str,
    found: &mut Vec<Reference>,
) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        if let TokenTree::Group(group) = tree {
            read_handles(group.stream(), handles, module, found);
        }
        let TokenTree::Ident(ident) = tree else {
            continue;
        };
        let name = ident.unraw().to_string();
        if !is_member(&trees, at) || !handles.contains(&name.as_str()) {
            continue;
        }
        let (mut written, next) = match trees.get(at + 1) {
            Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis => {
                // A method of that name that takes arguments is something else
                // (`AtomicBool::store`).
                if !group.stream().is_empty() {
                    continue;
                }
                (format!(".{name}()"), at + 2)
            }
            _ => (format!(".{name}"), at + 1),
        };
        if is_punct(&trees, next, '.')
            && let Some(TokenTree::Ident(method)) = trees.get(next + 1)
        {
            written.push('.');
            written.push_str(&method.unraw().to_string());
        }
        found.push(Reference {
            line: ident.span().start().line,
            module: module.to_owned(),
            target: Target::Handle { name, written },
        });
    }
}

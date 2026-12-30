//! The ways the code of a file the measure does not open is brought in by `include!`:
//! a call by whatever path, an import under another name, and a call among the tokens
//! of another macro, which are not parsed.

use proc_macro2::{Spacing, TokenStream, TokenTree};
use syn::ext::IdentExt as _;

/// The macro that brings in the code of a file the measure does not open.
const INCLUDE: &str = "include";

/// The crates whose `include` is that macro, wherever in them it is named
/// (`std::include`, `core::prelude::v1::include`).
const ITS_CRATES: [&str; 2] = ["std", "core"];

/// Whether a macro called by `path` is `include!`: `std::include!`, `core::include!`,
/// `::std::include!` and `r#include!` are the one macro.
pub(super) fn is_called_by(path: &syn::Path) -> bool {
    path.segments
        .last()
        .is_some_and(|segment| segment.ident.unraw() == INCLUDE)
}

/// The lines where the `use` item imports the macro under another name, under which
/// its calls would not be seen: `include as other` with no path before it, or with one
/// that begins at `std` or `core`.
///
/// The names of a crate are not resolved here, so an `include` of another path is taken
/// for what it most often is, a function or a module (`crate::filter::include`). That
/// lets through the macro where a crate exports it itself (`pub use std::include;`) and
/// another module imports that export under another name, and where `std` or `core`
/// has another name itself (`use std as base; use base::include as bring;`).
///
/// Not seen either, as only the expansion would show it: such a `use` written by a
/// macro (`macro_rules! alias { () => { use std::include as bring; }; }`). Only the
/// `use` items of the source are read, and among the tokens of a macro `include as`
/// may as well be a value of that name in a cast.
pub(super) fn aliases_in(item: &syn::ItemUse) -> Vec<usize> {
    fn aliases(tree: &syn::UseTree, root: Option<&syn::Ident>, lines: &mut Vec<usize>) {
        match tree {
            syn::UseTree::Path(path) => aliases(&path.tree, root.or(Some(&path.ident)), lines),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    aliases(tree, root, lines);
                }
            }
            syn::UseTree::Rename(rename) => {
                let of_the_macro = root.is_none_or(|root| {
                    let root = root.unraw().to_string();
                    ITS_CRATES.contains(&root.as_str())
                });
                if of_the_macro && rename.ident.unraw() == INCLUDE {
                    lines.push(rename.ident.span().start().line);
                }
            }
            syn::UseTree::Name(_) | syn::UseTree::Glob(_) => {}
        }
    }
    let mut lines = Vec::new();
    aliases(&item.tree, None, &mut lines);
    lines
}

/// The lines of the calls of `include!` among `tokens`, which a macro was called or
/// defined with, at any depth: the name `include` followed by a `!`, whatever the macro
/// is given after it (`include!("rows.rs")`, `include!$arguments`). A value of that
/// name that is compared (`include != 0`) is no call: its `!` is the first half of
/// another mark.
///
/// Not seen, as only the expansion would show it: a macro that is given the name and
/// calls what it was given (`$name!("rows.rs")`, called with `include`).
pub(super) fn calls_among(tokens: TokenStream) -> Vec<usize> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut lines = Vec::new();
    for (at, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(name)
                if name.unraw() == INCLUDE && begins_a_call(&trees[at + 1..]) =>
            {
                lines.push(name.span().start().line);
            }
            TokenTree::Group(group) => lines.extend(calls_among(group.stream())),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
    lines
}

/// Whether what follows a name begins with the `!` of a macro call: a `!` that is not
/// the first half of `!=`.
fn begins_a_call(after: &[TokenTree]) -> bool {
    let Some(TokenTree::Punct(mark)) = after.first() else {
        return false;
    };
    let unequal = mark.spacing() == Spacing::Joint
        && matches!(after.get(1), Some(TokenTree::Punct(next)) if next.as_char() == '=');
    mark.as_char() == '!' && !unequal
}

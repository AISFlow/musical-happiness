//! `cargo xtask check`, in the step "layers": where the server reads its environment.
//!
//! A variable read deep in the code is a setting nobody can find: the operator's
//! document (`docs/configuration.md`) does not list it, and the tests do not set it. So
//! the production code ([`crate::production`]) reads the process's environment in two
//! kinds of module alone: the configuration loader, `fvoci_server::config`, and the root
//! of a program (`main.rs`), where the process starts. Everything else is handed the
//! value. And every `"FVOCI_…"` text in the production code is a variable that
//! `docs/configuration.md` names. (That the loader's keys are listed with their
//! variables, the configuration's own tests hold.)

use std::collections::HashSet;

use anyhow::{Context as _, Result};
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;

mod scope;

use self::scope::{Kind, Scope};

pub(crate) const GUARD: Guard = Guard {
    name: "environment reads",
    switch: Switch::On,
    fix: "read the variable in fvoci_server::config (or the program's main.rs), pass the \
          value down, and name it in docs/configuration.md",
};

/// The operator's document of the settings, from the workspace root.
const DOCUMENT: &str = "docs/configuration.md";

/// The loader of the configuration, the one module of a library that reads the
/// environment.
const LOADER: &[&str] = &["fvoci_server", "config"];

/// The prefix of the variables the server reads.
const PREFIX: &str = "FVOCI_";

/// The paths that read the environment, by their last names: the standard library's
/// and those of `tracing_subscriber`'s filter.
const READS: [&[&str]; 8] = [
    &["env", "var"],
    &["env", "var_os"],
    &["env", "vars"],
    &["env", "vars_os"],
    &["EnvFilter", "from_env"],
    &["EnvFilter", "try_from_env"],
    &["EnvFilter", "from_default_env"],
    &["EnvFilter", "try_from_default_env"],
];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source or the document cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let sources = workspace.rust()?;
    let document = std::fs::read_to_string(workspace.root().join(DOCUMENT))
        .with_context(|| format!("reading {DOCUMENT}"))?;
    Ok((
        format!("{} sources", sources.len()),
        find(sources, &document),
    ))
}

/// The places of `sources` that read the environment where they may not, or name a
/// variable that `document` does not.
pub(crate) fn find(sources: &[Source], document: &str) -> Vec<Place> {
    let documented: HashSet<&str> = document
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| word.starts_with(PREFIX))
        .collect();
    let mut places = Vec::new();
    for source in sources {
        let mut reader = Reader::default();
        reader.visit_file(&source.syntax);
        if !may_read(source) {
            places.extend(reader.reads.iter().map(|(line, path)| {
                Place::new(
                    &source.file,
                    *line,
                    format!("reads the environment: {path}"),
                )
            }));
        }
        places.extend(
            reader
                .names
                .iter()
                .filter(|(_, name)| !documented.contains(name.as_str()))
                .map(|(line, name)| {
                    Place::new(&source.file, *line, format!("{name} is not in {DOCUMENT}"))
                }),
        );
    }
    places
}

/// Whether a source may read the environment: the loader, or a program's root.
fn may_read(source: &Source) -> bool {
    source.is_in(LOADER) || (source.module.len() == 2 && source.module[1] == "main")
}

/// Whether the globs of the scopes are asked for the first name of a path: they are for
/// a path as it is written, and not for the path of a `use` or of a glob, which would
/// open itself under itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Globs {
    Asked,
    Not,
}

/// How many `use` names deep a path is followed (`use e::var as v;` after
/// `use std::env as e;` is two): past it, a name bound to itself ends.
const ALIAS_DEPTH: usize = 8;

/// What a source reads of the environment and the variables it names.
#[derive(Default)]
struct Reader {
    /// The scopes the visit is in, the innermost last, so that a renamed read is read.
    scopes: Vec<Scope>,
    /// The line and the path of every read.
    reads: Vec<(usize, String)>,
    /// The line and the name of every `"FVOCI_…"` text.
    names: Vec<(usize, String)>,
}

impl Reader {
    /// The scopes whose names a path written in the scope `at` sees, the innermost
    /// first, each with its place in [`Reader::scopes`].
    fn in_view(&self, at: usize) -> impl Iterator<Item = (usize, &Scope)> {
        let mut outer = true;
        let scopes = self.scopes.get(..=at).unwrap_or_default();
        scopes
            .iter()
            .enumerate()
            .rev()
            .take_while(move |(_, scope)| {
                let seen = outer;
                outer = scope.kind != Kind::Module;
                seen
            })
    }

    /// The scope of the module around the module that the scope `at` is in: what
    /// `super` names there.
    fn parent_module(&self, at: usize) -> Option<usize> {
        let mut modules = (0..=at).rev().filter(|index| {
            self.scopes
                .get(*index)
                .is_some_and(|scope| scope.kind == Kind::Module)
        });
        modules.next()?;
        modules.next()
    }

    /// What `names`, written in the scope `at`, may stand for, followed `depth` names
    /// deep. The scopes in view are asked from the innermost out: in the first where a
    /// name alone is a local, it stands for itself, though only up to the parameters of
    /// the function it is written in, past which locals are another function's, and only
    /// as written in the code: what a `use` or a glob names is a path, which no local
    /// hides (`let e = (); use e::*;` opens the module `e`); where
    /// its first name is a `use` name, it stands for each path the `use` binds it to;
    /// where it is an item the scope declares, for itself; and each glob of a scope asked
    /// before any of these opens it under the glob's path, as Rust lets a scope's own
    /// names hide its globs'. A leading `super` is read in the module around (`use
    /// super::*;` too, as a glob of `super`), and nowhere else does a module see
    /// another's names.
    fn resolve(&self, names: &[String], depth: usize, at: usize, globs: Globs) -> Vec<Vec<String>> {
        let Some((first, rest)) = names.split_first() else {
            return Vec::new();
        };
        if depth >= ALIAS_DEPTH {
            return vec![names.to_vec()];
        }
        if first == "super" {
            return match self.parent_module(at) {
                Some(parent) => self.resolve(rest, depth + 1, parent, globs),
                None => vec![names.to_vec()],
            };
        }
        let mut paths = Vec::new();
        let mut locals = depth == 0;
        for (index, scope) in self.in_view(at) {
            if rest.is_empty() && locals && scope.locals.contains(first) {
                paths.push(names.to_vec());
                return paths;
            }
            locals &= scope.kind != Kind::Function;
            if let Some(bound) = scope.names.get(first) {
                for path in bound {
                    let path = [path.as_slice(), rest].concat();
                    paths.extend(self.resolve(&path, depth + 1, index, Globs::Not));
                }
                return paths;
            }
            let own = if rest.is_empty() {
                &scope.values
            } else {
                &scope.types
            };
            if own.contains(first) {
                paths.push(names.to_vec());
                return paths;
            }
            if globs == Globs::Not {
                continue;
            }
            for glob in &scope.globs {
                // `use super::*;` opens the names of the module around, read there; any
                // other glob, its path as read here, under which the names go as written.
                if glob.first().is_some_and(|name| name == "super") {
                    let path = [glob.as_slice(), names].concat();
                    paths.extend(self.resolve(&path, depth + 1, index, Globs::Asked));
                } else {
                    for prefix in self.resolve(glob, depth + 1, index, Globs::Not) {
                        paths.push([prefix.as_slice(), names].concat());
                    }
                }
            }
        }
        paths.push(names.to_vec());
        paths
    }

    /// A path, read when any path it may stand for ends in one of [`READS`].
    fn path(&mut self, line: usize, written: &[String]) {
        let reads = |names: &Vec<String>| {
            READS.iter().any(|read| {
                names.len() >= read.len()
                    && names[names.len() - read.len()..]
                        .iter()
                        .zip(read.iter())
                        .all(|(name, wanted)| name == wanted)
            })
        };
        let here = self.scopes.len().saturating_sub(1);
        if let Some(names) = self
            .resolve(written, 0, here, Globs::Asked)
            .iter()
            .find(|names| reads(names))
        {
            let mut path = written.join("::");
            if names != written {
                path = format!("{path} ({})", names.join("::"));
            }
            self.reads.push((line, path));
        }
    }

    fn text(&mut self, line: usize, text: &str) {
        let is_variable = text.strip_prefix(PREFIX).is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        });
        if is_variable {
            self.names.push((line, text.to_owned()));
        }
    }

    /// The paths and texts among the tokens of a macro, which syn leaves unparsed: a
    /// path is names joined by `::`.
    fn tokens(&mut self, tokens: TokenStream) {
        let mut path = Vec::new();
        let mut line = 0;
        let mut colons = 0;
        for token in tokens {
            match token {
                TokenTree::Ident(name) => {
                    if colons != 2 || path.is_empty() {
                        self.end_path(line, &mut path);
                        line = name.span().start().line;
                    }
                    path.push(name.to_string());
                    colons = 0;
                }
                TokenTree::Punct(punct) if punct.as_char() == ':' => colons += 1,
                other => {
                    self.end_path(line, &mut path);
                    colons = 0;
                    match other {
                        TokenTree::Group(group) => self.tokens(group.stream()),
                        TokenTree::Literal(literal) => self.literal(&literal),
                        TokenTree::Ident(_) | TokenTree::Punct(_) => {}
                    }
                }
            }
        }
        self.end_path(line, &mut path);
    }

    /// Reads a path gathered from the tokens of a macro, and starts the next.
    fn end_path(&mut self, line: usize, path: &mut Vec<String>) {
        if !path.is_empty() {
            self.path(line, path);
            path.clear();
        }
    }

    /// A literal among the tokens of a macro, read if it is a string.
    fn literal(&mut self, literal: &proc_macro2::Literal) {
        if let Ok(syn::Lit::Str(text)) = syn::parse_str::<syn::Lit>(&literal.to_string()) {
            self.text(literal.span().start().line, &text.value());
        }
    }

    /// Visits a function with its parameters in a scope of their own.
    fn function(&mut self, signature: &syn::Signature, visit: impl FnOnce(&mut Self)) {
        let patterns = signature.inputs.iter().filter_map(|input| match input {
            syn::FnArg::Typed(typed) => Some(&*typed.pat),
            syn::FnArg::Receiver(_) => None,
        });
        self.scopes.push(Scope::bound(Kind::Function, patterns));
        visit(self);
        self.scopes.pop();
    }

    /// The paths a `use` names, each with its names.
    fn use_tree(&mut self, line: usize, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.use_tree(line, prefix, &path.tree);
                prefix.pop();
            }
            syn::UseTree::Name(name) => {
                prefix.push(name.ident.to_string());
                self.path(line, prefix);
                prefix.pop();
            }
            syn::UseTree::Rename(rename) => {
                prefix.push(rename.ident.to_string());
                self.path(line, prefix);
                prefix.pop();
            }
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.use_tree(line, prefix, tree);
                }
            }
            syn::UseTree::Glob(_) => {}
        }
    }
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.scopes.push(Scope::of(file.items.iter()));
        visit::visit_file(self, file);
        self.scopes.pop();
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.iter().flat_map(|(_, items)| items);
        self.scopes.push(Scope::of(items));
        visit::visit_item_mod(self, module);
        self.scopes.pop();
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let items = block.stmts.iter().filter_map(|statement| match statement {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        self.scopes.push(Scope {
            kind: Kind::Block,
            ..Scope::of(items)
        });
        visit::visit_block(self, block);
        self.scopes.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.function(&item.sig, |reader| visit::visit_item_fn(reader, item));
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(&item.sig, |reader| visit::visit_impl_item_fn(reader, item));
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        self.function(&item.sig, |reader| visit::visit_trait_item_fn(reader, item));
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        self.scopes
            .push(Scope::bound(Kind::Block, closure.inputs.iter()));
        visit::visit_expr_closure(self, closure);
        self.scopes.pop();
    }

    fn visit_expr_if(&mut self, branch: &'ast syn::ExprIf) {
        // What its condition's `let`s bind is seen in the rest of the condition and in
        // the block, not in the `else`.
        self.scopes
            .push(Scope::bound(Kind::Block, std::iter::empty()));
        for attribute in &branch.attrs {
            self.visit_attribute(attribute);
        }
        self.visit_expr(&branch.cond);
        self.visit_block(&branch.then_branch);
        self.scopes.pop();
        if let Some((_, otherwise)) = &branch.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, looped: &'ast syn::ExprWhile) {
        self.scopes
            .push(Scope::bound(Kind::Block, std::iter::empty()));
        visit::visit_expr_while(self, looped);
        self.scopes.pop();
    }

    fn visit_expr_let(&mut self, bound: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, bound);
        // Bound past its scrutinee, in the scope of the `if`, `while` or arm around it.
        if let Some(scope) = self.scopes.last_mut() {
            scope.bind(&bound.pat);
        }
    }

    fn visit_expr_for_loop(&mut self, looped: &'ast syn::ExprForLoop) {
        for attribute in &looped.attrs {
            self.visit_attribute(attribute);
        }
        // What it goes over is read outside it; its pattern binds for its body alone.
        self.visit_expr(&looped.expr);
        self.scopes
            .push(Scope::bound(Kind::Block, std::iter::once(&*looped.pat)));
        self.visit_pat(&looped.pat);
        self.visit_block(&looped.body);
        self.scopes.pop();
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        // Its pattern binds for its guard and its body.
        self.scopes
            .push(Scope::bound(Kind::Block, std::iter::once(&arm.pat)));
        visit::visit_arm(self, arm);
        self.scopes.pop();
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        // Bound from here on: not in its own initializer, nor in its `else`.
        if let Some(scope) = self.scopes.last_mut() {
            scope.bind(&local.pat);
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let names: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        self.path(path.span().start().line, &names);
        visit::visit_path(self, path);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.use_tree(item.span().start().line, &mut Vec::new(), &item.tree);
    }

    fn visit_lit_str(&mut self, text: &'ast syn::LitStr) {
        self.text(text.span().start().line, &text.value());
    }

    fn visit_macro(&mut self, called: &'ast syn::Macro) {
        self.tokens(called.tokens.clone());
        visit::visit_macro(self, called);
    }
}

#[cfg(test)]
mod tests;

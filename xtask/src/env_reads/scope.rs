//! The names a scope of a source binds, for [`super::Reader`] to tell what a path stands
//! for: those of its `use` declarations and items, its globs, and its locals.

use std::collections::{HashMap, HashSet};

use syn::visit::{self, Visit};

/// What a scope is, which says what it sees of the scopes around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Kind {
    /// A module: it sees no other scope's names.
    #[default]
    Module,
    /// A block, the parameters of a closure, or what an `if let`, a `while let`, a `for`
    /// loop or a match arm binds: it sees the scopes around it, their locals too.
    Block,
    /// The parameters of a function: it sees the items, `use` names and globs of the
    /// scopes around it, but not their locals. An item cannot use a local around it
    /// (rustc refuses one that tries, E0434), so a name there is never such a local.
    Function,
}

/// The names the `use` declarations of one scope bring in, a module, a block or the
/// parameters of a function or a closure, each with every path it stands for there
/// (`use std::env as process_env;` makes `process_env` stand for `std::env`), the paths
/// its globs (`use std::env::*;`) open, the names of the items it declares, and its
/// locals; items and locals hide what a glob brings: those of values (a function, a
/// constant, a parameter, a `let`) hide a name called, those of types and modules the
/// first name of a longer path.
#[derive(Default)]
pub(super) struct Scope {
    pub(super) names: HashMap<String, Vec<Vec<String>>>,
    pub(super) globs: Vec<Vec<String>>,
    pub(super) values: HashSet<String>,
    pub(super) types: HashSet<String>,
    /// The values bound in it so far: the parameters of a function or a closure, and the
    /// `let` bindings of a block read up to here, which hide a name from their
    /// declaration on and not before.
    pub(super) locals: HashSet<String>,
    pub(super) kind: Kind,
}

impl Scope {
    /// The scope of `items` as a module's, which does not see the scope around it.
    pub(super) fn of<'a>(items: impl Iterator<Item = &'a syn::Item>) -> Self {
        let mut scope = Self::default();
        for item in items {
            if let syn::Item::Use(used) = item {
                scope.gather(&mut Vec::new(), &used.tree);
            } else if let Some((name, namespace)) = declared(item) {
                if namespace != Namespace::Types {
                    scope.values.insert(name.to_string());
                }
                if namespace != Namespace::Values {
                    scope.types.insert(name.to_string());
                }
            }
        }
        scope
    }

    /// The scope of what patterns bind, whose names are its locals: the parameters of a
    /// function (`Kind::Function`) or a closure, a `for` loop's pattern or a match arm's
    /// (`Kind::Block`). An `if let` or a `while let` starts with none, and takes its
    /// bindings as its condition is read.
    pub(super) fn bound<'a>(kind: Kind, patterns: impl Iterator<Item = &'a syn::Pat>) -> Self {
        let mut scope = Self {
            kind,
            ..Self::default()
        };
        for pattern in patterns {
            scope.bind(pattern);
        }
        scope
    }

    /// Takes the names a pattern binds for locals of the scope: not those bound in a type
    /// or an expression it holds (`let b: [u8; { let var = 1; var }]`), which are a
    /// block's of their own.
    pub(super) fn bind(&mut self, pattern: &syn::Pat) {
        struct Bindings<'s>(&'s mut HashSet<String>);
        impl<'ast> Visit<'ast> for Bindings<'_> {
            fn visit_pat_ident(&mut self, bound: &'ast syn::PatIdent) {
                self.0.insert(bound.ident.to_string());
                visit::visit_pat_ident(self, bound);
            }

            fn visit_type(&mut self, _: &'ast syn::Type) {}

            fn visit_expr(&mut self, _: &'ast syn::Expr) {}
        }
        Bindings(&mut self.locals).visit_pat(pattern);
    }

    /// The names of a `use` tree under `prefix`, gathered.
    fn gather(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.gather(prefix, &path.tree);
                prefix.pop();
            }
            syn::UseTree::Name(name) => self.add(prefix, &name.ident, None),
            syn::UseTree::Rename(rename) => self.add(prefix, &rename.ident, Some(&rename.rename)),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.gather(prefix, tree);
                }
            }
            syn::UseTree::Glob(_) => self.globs.push(prefix.clone()),
        }
    }

    /// `prefix::name`, or `prefix::name as alias`; `self` is the prefix itself.
    fn add(&mut self, prefix: &[String], name: &syn::Ident, alias: Option<&syn::Ident>) {
        let mut path = prefix.to_vec();
        if name != "self" {
            path.push(name.to_string());
        }
        let alias = alias
            .map(ToString::to_string)
            .or_else(|| path.last().cloned());
        if let Some(alias) = alias.filter(|alias| alias != "_") {
            self.names.entry(alias).or_default().push(path);
        }
    }
}

/// Which of a scope's names an item's is: a value's, a type's or module's, or both (a
/// tuple or unit struct, whose name is also its constructor's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Namespace {
    Values,
    Types,
    Both,
}

/// The name an item declares in its scope, and of what, if it declares one there; a
/// macro's is in a namespace of its own, which no path read here is in.
fn declared(item: &syn::Item) -> Option<(&syn::Ident, Namespace)> {
    match item {
        syn::Item::Const(item) => Some((&item.ident, Namespace::Values)),
        syn::Item::Fn(item) => Some((&item.sig.ident, Namespace::Values)),
        syn::Item::Static(item) => Some((&item.ident, Namespace::Values)),
        syn::Item::Struct(item) => Some((
            &item.ident,
            match item.fields {
                syn::Fields::Named(_) => Namespace::Types,
                _ => Namespace::Both,
            },
        )),
        syn::Item::Enum(item) => Some((&item.ident, Namespace::Types)),
        syn::Item::ExternCrate(item) => Some((
            item.rename.as_ref().map_or(&item.ident, |(_, name)| name),
            Namespace::Types,
        )),
        syn::Item::Mod(item) => Some((&item.ident, Namespace::Types)),
        syn::Item::Trait(item) => Some((&item.ident, Namespace::Types)),
        syn::Item::TraitAlias(item) => Some((&item.ident, Namespace::Types)),
        syn::Item::Type(item) => Some((&item.ident, Namespace::Types)),
        syn::Item::Union(item) => Some((&item.ident, Namespace::Types)),
        _ => None,
    }
}

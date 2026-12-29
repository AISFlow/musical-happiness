//! The reader of a file: it walks the syntax tree, notes every path the file writes and
//! every name it gives, and resolves the names once all of them are known.

mod tokens;

pub(super) use tokens::read_handles;

use std::collections::BTreeSet;

use syn::ext::IdentExt as _;
use syn::visit::{self, Visit};

use super::{Alias, Declared, Reference, Source, Target};
use tokens::Text;

/// Whether an attribute may take the item it is on away: `#[cfg(…)]`, and
/// `#[cfg_attr(…)]`, which may hold one.
fn is_conditional(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("cfg") || attribute.path().is_ident("cfg_attr")
}

/// Where a written path starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    /// At what is in sight where it is written.
    Scope,
    /// At the crates: `::name::…`.
    Crates,
}

impl Start {
    /// Where a path starts that syn has parsed.
    fn of(leading_colon: Option<&syn::token::PathSep>) -> Self {
        leading_colon.map_or(Self::Scope, |_| Self::Crates)
    }
}

/// A module whose items are being read, with the names of the modules declared in it.
struct Scope {
    module: Vec<String>,
    children: BTreeSet<String>,
    /// Which of [`Reader::sights`] is this module's.
    sight: usize,
}

/// A path as the file writes it, resolved as far as the modules tell.
struct Written {
    line: usize,
    /// Which of [`Reader::sights`] the path is written in.
    sight: usize,
    /// The path: absolute, or as written where its first name is not known yet.
    names: Vec<String>,
    /// Whether the first name may be one the file gave with `use` or `type`.
    open: bool,
    /// The name this path is given, if it is the target of a `use` or part of a `type`.
    alias: Option<String>,
    /// Whether it is written inside the body of a function.
    in_body: bool,
}

#[derive(Default)]
pub(super) struct Reader {
    /// The module of the file, then the inline modules down to the code being read.
    scopes: Vec<Scope>,
    /// For every module of the file: the module, then the modules around it in the
    /// file, outwards. The names given in any of them are in sight in the first.
    sights: Vec<Vec<String>>,
    written: Vec<Written>,
    /// The lines of `include!`.
    included: Vec<usize>,
    declared: Vec<Declared>,
    /// What becomes [`Source::modules`] and [`Source::conditional`].
    pub(super) modules: Vec<String>,
    conditional: Vec<String>,
    /// The name the paths being read are given: inside `type Name = …`.
    naming: Option<String>,
    /// How many bodies of functions, and other blocks, are around the code being read.
    bodies: usize,
}

impl Reader {
    pub(super) fn read_items(
        &mut self,
        module: Vec<String>,
        items: &[syn::Item],
        attributes: &[syn::Attribute],
    ) {
        let children = items
            .iter()
            .filter_map(|item| match item {
                syn::Item::Mod(module) => Some(module.ident.unraw().to_string()),
                _ => None,
            })
            .collect();
        let mut sight = vec![module.join("::")];
        sight.extend(
            self.scopes
                .iter()
                .rev()
                .map(|scope| scope.module.join("::")),
        );
        self.sights.push(sight);
        self.scopes.push(Scope {
            module,
            children,
            sight: self.sights.len() - 1,
        });
        for attribute in attributes {
            self.visit_attribute(attribute);
        }
        for item in items {
            self.visit_item(item);
        }
        self.scopes.pop();
    }

    /// The module of the code being read.
    fn module(&self) -> &[String] {
        self.scopes.last().map_or(&[], |scope| &scope.module)
    }

    /// Makes a path absolute as far as the modules tell: the path, and whether its
    /// first name is still open. `None` for a path that leads nowhere outside what it
    /// is written in (`Self::…`, more `super` than there are modules).
    fn resolve(&self, start: Start, names: &[String]) -> Option<(Vec<String>, bool)> {
        let (first, mut rest) = names.split_first()?;
        if start == Start::Crates {
            return Some((names.to_vec(), false));
        }
        let mut path = match first.as_str() {
            "Self" => return None,
            "crate" => vec![self.scopes.first()?.module.first()?.clone()],
            "self" => self.module().to_vec(),
            "super" => {
                let mut path = self.module().to_vec();
                path.pop()?;
                path
            }
            // A module declared here, or around an inline module.
            _ => match self
                .scopes
                .iter()
                .rev()
                .find(|scope| scope.children.contains(first))
            {
                Some(scope) => {
                    let mut path = scope.module.clone();
                    path.push(first.clone());
                    path
                }
                None => return Some((names.to_vec(), true)),
            },
        };
        if matches!(first.as_str(), "self" | "super") {
            // `super::super::a`, and `self::super::a`.
            while let Some((next, after)) = rest.split_first()
                && next == "super"
            {
                path.pop()?;
                rest = after;
            }
            if path.is_empty() {
                return None;
            }
        }
        path.extend(rest.iter().cloned());
        Some((path, false))
    }

    /// Notes a path. `alias` is the name a `use` gives it.
    fn record(&mut self, start: Start, names: &[String], line: usize, alias: Option<&str>) {
        let Some((names, open)) = self.resolve(start, names) else {
            return;
        };
        let alias = alias
            .map(|name| format!("{}::{name}", self.module().join("::")))
            .or_else(|| self.naming.clone());
        self.written.push(Written {
            line,
            sight: self.scopes.last().map_or(0, |scope| scope.sight),
            names,
            open,
            alias,
            in_body: self.bodies > 0,
        });
    }

    /// Notes the path of an import. One name alone is a crate there, where it is no
    /// module in sight: `use fvoci_store as database;`.
    fn record_import(&mut self, start: Start, names: &[String], line: usize, alias: Option<&str>) {
        let start = match self.resolve(start, names) {
            Some((_, true)) if names.len() == 1 => Start::Crates,
            _ => start,
        };
        self.record(start, names, line, alias);
    }

    fn read_use(&mut self, start: Start, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.unraw().to_string());
                self.read_use(start, prefix, &path.tree);
                prefix.pop();
            }
            syn::UseTree::Name(syn::UseName { ident }) => {
                self.record_used(start, prefix, ident, Some(ident));
            }
            syn::UseTree::Rename(syn::UseRename { ident, rename, .. }) => {
                self.record_used(start, prefix, ident, (rename != "_").then_some(rename));
            }
            syn::UseTree::Glob(glob) => {
                prefix.push("*".to_owned());
                self.record(start, prefix, glob.star_token.span.start().line, None);
                prefix.pop();
            }
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.read_use(start, prefix, tree);
                }
            }
        }
    }

    /// Notes the last name of a `use`: `prefix::name`, given the name `alias`.
    fn record_used(
        &mut self,
        start: Start,
        prefix: &mut Vec<String>,
        name: &proc_macro2::Ident,
        alias: Option<&proc_macro2::Ident>,
    ) {
        let line = name.span().start().line;
        // `use a::{self}` names `a`, and gives it the name `a`.
        if name == "self" && !prefix.is_empty() {
            let alias = match alias {
                Some(alias) if alias != "self" => Some(alias.unraw().to_string()),
                Some(_) => prefix.last().cloned(),
                None => None,
            };
            self.record_import(start, prefix, line, alias.as_deref());
        } else {
            let alias = alias.map(|alias| alias.unraw().to_string());
            prefix.push(name.unraw().to_string());
            self.record_import(start, prefix, line, alias.as_deref());
            prefix.pop();
        }
    }

    /// Resolves the first names that were left open against the names the file gives,
    /// now that all of them are known.
    pub(super) fn finish(self) -> Source {
        let given: BTreeSet<&str> = self
            .written
            .iter()
            .filter_map(|written| written.alias.as_deref())
            .collect();
        let mut source = Source {
            declared: self.declared,
            modules: self.modules,
            conditional: self.conditional,
            ..Source::default()
        };
        for written in &self.written {
            let sight = self
                .sights
                .get(written.sight)
                .map_or(&[][..], Vec::as_slice);
            let starts_at = written
                .names
                .first()
                .filter(|_| written.open)
                .and_then(|first| {
                    sight
                        .iter()
                        .map(|module| format!("{module}::{first}"))
                        .find(|name| given.contains(name.as_str()))
                })
                // A name is not given to itself: `use a::a;`.
                .filter(|name| written.alias.as_ref() != Some(name));
            let path = match &starts_at {
                Some(name) => {
                    let mut path = vec![name.clone()];
                    path.extend(written.names.iter().skip(1).cloned());
                    path.join("::")
                }
                None => written.names.join("::"),
            };
            if let Some(name) = &written.alias {
                source.aliases.push(Alias {
                    name: name.clone(),
                    target: path.clone(),
                    in_body: written.in_body,
                });
            }
            source.references.push(Reference {
                line: written.line,
                module: sight.first().cloned().unwrap_or_default(),
                target: Target::Path {
                    path,
                    open: written.open && starts_at.is_none(),
                },
            });
        }
        let module = self.sights.first().and_then(|sight| sight.first());
        for line in self.included {
            source.references.push(Reference {
                line,
                module: module.cloned().unwrap_or_default(),
                target: Target::Included,
            });
        }
        source
    }
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let mut module = self.module().to_vec();
        module.push(node.ident.unraw().to_string());
        if self.bodies > 0 || node.attrs.iter().any(is_conditional) {
            self.conditional.push(module.join("::"));
        }
        if let Some((_, items)) = &node.content {
            if self.bodies == 0 {
                self.modules.push(module.join("::"));
            }
            self.read_items(module, items, &node.attrs);
            return;
        }
        for attribute in &node.attrs {
            self.visit_attribute(attribute);
        }
        let inline_parents = self
            .scopes
            .iter()
            .skip(1)
            .filter_map(|scope| scope.module.last().cloned())
            .collect();
        self.declared.push(Declared {
            module,
            inline_parents,
            path_attribute: node.attrs.iter().find_map(crate::files::path_attribute),
        });
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        self.bodies += 1;
        visit::visit_block(self, node);
        self.bodies -= 1;
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        self.read_use(
            Start::of(node.leading_colon.as_ref()),
            &mut Vec::new(),
            &node.tree,
        );
    }

    fn visit_item_extern_crate(&mut self, node: &'ast syn::ItemExternCrate) {
        let name = node.ident.unraw().to_string();
        let alias = match &node.rename {
            Some((_, rename)) if rename != "_" => rename.unraw().to_string(),
            _ => name.clone(),
        };
        let line = node.ident.span().start().line;
        if name == "self" {
            // `extern crate self as name;` gives the crate itself a name.
            self.record(Start::Scope, &["crate".to_owned()], line, Some(&alias));
        } else {
            self.record(Start::Crates, &[name], line, Some(&alias));
        }
    }

    /// `type Name = …` gives `Name` to every path of the type it stands for.
    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        let name = format!("{}::{}", self.module().join("::"), node.ident.unraw());
        let outer = self.naming.replace(name);
        visit::visit_item_type(self, node);
        self.naming = outer;
    }

    fn visit_path(&mut self, node: &'ast syn::Path) {
        if let Some(first) = node.segments.first() {
            let names: Vec<String> = node
                .segments
                .iter()
                .map(|segment| segment.ident.unraw().to_string())
                .collect();
            let start = Start::of(node.leading_colon.as_ref());
            self.record(start, &names, first.ident.span().start().line, None);
        }
        visit::visit_path(self, node);
    }

    /// `pub(crate)` and `pub(in path)` say who may see an item, not what the item uses.
    fn visit_visibility(&mut self, _: &'ast syn::Visibility) {}

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        self.visit_path(&node.path);
        if node.path.is_ident("include") {
            self.included.push(node.bang_token.span.start().line);
        }
        self.read_tokens(node.tokens.clone(), Text::IsText);
    }

    fn visit_meta_list(&mut self, node: &'ast syn::MetaList) {
        self.visit_path(&node.path);
        self.read_tokens(node.tokens.clone(), Text::MayBePath);
    }
}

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

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result};
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;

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

/// The names the `use` declarations of one scope bring in, a module or a block, each
/// with every path it stands for there (`use std::env as process_env;` makes
/// `process_env` stand for `std::env`), and the paths its globs (`use std::env::*;`)
/// open. A block sees the names of the scope around it; a module does not.
#[derive(Default)]
struct Scope {
    names: HashMap<String, Vec<Vec<String>>>,
    globs: Vec<Vec<String>>,
    sees_outer: bool,
}

impl Scope {
    /// The scope of `items`, a module's (`sees_outer` false) or a block's.
    fn of<'a>(items: impl Iterator<Item = &'a syn::Item>, sees_outer: bool) -> Self {
        let mut scope = Self {
            sees_outer,
            ..Self::default()
        };
        for item in items {
            if let syn::Item::Use(used) = item {
                scope.gather(&mut Vec::new(), &used.tree);
            }
        }
        scope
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
    /// The scopes whose names a path written here sees, the innermost first.
    fn in_view(&self) -> impl Iterator<Item = &Scope> {
        let mut outer = true;
        self.scopes.iter().rev().take_while(move |scope| {
            let seen = outer;
            outer = scope.sees_outer;
            seen
        })
    }

    /// The paths a `use` in view binds `name` to.
    fn bound(&self, name: &str) -> Option<&Vec<Vec<String>>> {
        self.in_view().find_map(|scope| scope.names.get(name))
    }

    /// What `names` may stand for: with its first name replaced by each path a `use` in
    /// view binds it to, followed `depth` names deep; `names` itself when nothing binds
    /// it.
    fn unalias(&self, names: &[String], depth: usize) -> Vec<Vec<String>> {
        match names.split_first() {
            Some((first, rest)) if depth < ALIAS_DEPTH && self.bound(first).is_some() => self
                .bound(first)
                .into_iter()
                .flatten()
                .flat_map(|path| self.unalias(path, depth + 1))
                .map(|path| path.into_iter().chain(rest.iter().cloned()).collect())
                .collect(),
            _ => vec![names.to_vec()],
        }
    }

    /// What `names` may stand for ([`Reader::unalias`]); and, if no `use` names its first
    /// name, the same under each glob in view, as Rust lets a named import hide a glob's.
    fn expand(&self, names: &[String]) -> Vec<Vec<String>> {
        let mut paths = self.unalias(names, 0);
        if names
            .first()
            .is_some_and(|first| self.bound(first).is_none())
        {
            for glob in self.in_view().flat_map(|scope| &scope.globs) {
                for prefix in self.unalias(glob, 0) {
                    paths.push(prefix.into_iter().chain(names.iter().cloned()).collect());
                }
            }
        }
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
        if let Some(names) = self.expand(written).iter().find(|names| reads(names)) {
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
        self.scopes.push(Scope::of(file.items.iter(), false));
        visit::visit_file(self, file);
        self.scopes.pop();
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.iter().flat_map(|(_, items)| items);
        self.scopes.push(Scope::of(items, false));
        visit::visit_item_mod(self, module);
        self.scopes.pop();
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        let items = block.stmts.iter().filter_map(|statement| match statement {
            syn::Stmt::Item(item) => Some(item),
            _ => None,
        });
        self.scopes.push(Scope::of(items, true));
        visit::visit_block(self, block);
        self.scopes.pop();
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
mod tests {
    use super::*;
    use crate::guard::assert_places;

    /// What a probe that passes finds.
    const NONE: [String; 0] = [];

    const DOCUMENTED: &str = "| `FVOCI_PORT` | the port |";

    fn places(module: &[&str], text: &str) -> Vec<String> {
        let module = module.iter().map(|name| (*name).to_owned()).collect();
        let source = Source::parse("crates/x/src/probe.rs", module, text.to_owned())
            .expect("the probe parses");
        find(&[source], DOCUMENTED)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_read_outside_the_loader_is_refused() {
        for text in [
            "fn a() { let _ = std::env::var(\"FVOCI_PORT\"); }",
            "fn a() { std::env::var_os(\"X\"); }",
            "use std::env;\nfn a() { env::vars(); }",
            "use std::env::var;\nfn a() {}",
            "fn a() { tracing_subscriber::EnvFilter::try_from_env(\"FVOCI_PORT\"); }",
            "fn a() { let v = vec![std::env::var(\"FVOCI_PORT\")]; }",
            "fn a() { tracing::info!(\"{:?}\", ::std::env::var_os(\"X\")); }",
            "use std::env as process_env;\nfn a() { process_env::var(\"FVOCI_PORT\"); }",
            "fn a() { e::var_os(\"X\"); }\nuse std::{env as e, io};",
            "use std::env::{self as e};\nfn a() { e::vars(); }",
            "use std::env as e;\nfn a() { tracing::info!(\"{:?}\", e::var(\"X\")); }",
        ] {
            let found = places(&["fvoci_server", "app", "probe"], text);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert!(
                found[0].starts_with("crates/x/src/probe.rs:")
                    && found[0].contains("reads the environment"),
                "{found:?}"
            );
        }
        // The import of a read is one, and the renamed call another.
        assert_places(
            &places(
                &["fvoci_server", "app", "probe"],
                "use std::env::var as v;\nfn a() { v(\"FVOCI_PORT\"); }",
            ),
            &[
                ("crates/x/src/probe.rs:1", "std::env::var"),
                ("crates/x/src/probe.rs:2", "v (std::env::var)"),
            ],
        );
        // A name is bound in its module: another module's binding of it is another name.
        assert_places(
            &places(
                &["fvoci_server", "app", "probe"],
                "mod a {\n    use std::env as m;\n    fn b() { m::var_os(\"X\"); }\n}\n\
                 mod c {\n    use std::io as m;\n}\n",
            ),
            &[("crates/x/src/probe.rs:3", "m::var_os (std::env::var_os)")],
        );
    }

    #[test]
    fn a_name_stands_for_what_its_scope_binds() {
        let app = ["fvoci_server", "app", "probe"];
        let elsewhere = "mod a {\n    use std::env as m;\n}\n\
                         mod b {\n    use crate::app as m;\n    fn c() { m::var(\"x\"); }\n}\n";
        assert_eq!(places(&app, elsewhere), NONE, "m is crate::app in b");
        let blocks = "fn a() {\n    use std::env as m;\n    m::var(\"X\");\n}\n\
                      fn b() {\n    m::var(\"X\");\n}\nmod m {\n    pub fn var(_: &str) {}\n}\n";
        assert_places(
            &places(&app, blocks),
            &[("crates/x/src/probe.rs:3", "std::env::var")],
        );
        let inner = "use std::env as e;\nfn a() {\n    if true {\n        \
                     e::var(\"X\");\n    }\n}\n";
        assert_places(
            &places(&app, inner),
            &[("crates/x/src/probe.rs:4", "e::var")],
        );
    }

    #[test]
    fn globs_and_aliases_of_aliases_are_followed() {
        let app = ["fvoci_server", "app", "probe"];
        let glob = "use std::env::*;\nfn a() { var(\"X\"); }\n";
        assert_places(
            &places(&app, glob),
            &[("crates/x/src/probe.rs:2", "var (std::env::var)")],
        );
        let twice = "use std::env as e;\nuse e::var as v;\nfn a() { v(\"X\"); }\n";
        assert_places(
            &places(&app, twice),
            &[
                ("crates/x/src/probe.rs:2", "e::var (std::env::var)"),
                ("crates/x/src/probe.rs:3", "v (std::env::var)"),
            ],
        );
        let cycle = "use a::b as a;\nfn c() { a::var(\"X\"); }\n";
        assert_eq!(places(&app, cycle), NONE, "a name bound to itself ends");
    }

    #[test]
    fn the_loader_a_programs_root_and_tests_may_read() {
        let read = "fn a() { std::env::var(\"FVOCI_PORT\"); }";
        assert_eq!(places(&["fvoci_server", "config"], read), NONE);
        assert_eq!(places(&["fvoci_server", "config", "mail"], read), NONE);
        assert_eq!(places(&["fvoci_server", "main"], read), NONE);
        let tested = "#[cfg(test)]\nmod tests { fn a() { std::env::var(\"X\"); } }";
        assert_eq!(places(&["fvoci_server", "app"], tested), NONE);
        let not_a_read = "fn a() { let env = 1; std::env::temp_dir(); }";
        assert_eq!(places(&["fvoci_server", "app"], not_a_read), NONE);
    }

    #[test]
    fn a_variable_the_document_does_not_name_is_refused() {
        let found = places(
            &["fvoci_server", "config"],
            "const A: &str = \"FVOCI_HIDDEN\";\nfn b() { tracing::info!(\"{}\", \"FVOCI_TOO\"); }",
        );
        assert_places(
            &found,
            &[
                ("crates/x/src/probe.rs:1", "FVOCI_HIDDEN is not in"),
                ("crates/x/src/probe.rs:2", "FVOCI_TOO is not in"),
            ],
        );
        assert_eq!(
            places(
                &["fvoci_server", "config"],
                "const A: &str = \"FVOCI_PORT\";"
            ),
            NONE
        );
        // A part of a documented name is not documented.
        assert_places(
            &places(
                &["fvoci_server", "config"],
                "const A: &str = \"FVOCI_POR\";",
            ),
            &[("crates/x/src/probe.rs:1", "FVOCI_POR is not in")],
        );
        assert_eq!(
            places(
                &["fvoci_server", "config"],
                "const A: &str = \"FVOCI_ is\";"
            ),
            NONE
        );
    }
}

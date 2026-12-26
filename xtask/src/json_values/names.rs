//! The names the modules know the untyped types of `serde_json` by: those a module imports
//! from `serde_json`, and those it imports from a module that has them (`use super::Value`).

use std::collections::{BTreeMap, BTreeSet};

use syn::visit::{self, Visit};

use super::UNTYPED;
use crate::layers::CRATES;
use crate::production::Source;

/// The names of the untyped types, by the module that has them.
pub(super) struct Names(BTreeMap<Vec<String>, BTreeSet<String>>);

impl Names {
    /// The names in the modules of `sources`, followed from module to module until no
    /// `use` brings another.
    pub(super) fn of(sources: &[Source]) -> Self {
        let uses: Vec<Use> = sources.iter().flat_map(uses_of).collect();
        let mut names = Self(BTreeMap::new());
        loop {
            let mut grew = false;
            for one in &uses {
                for name in names.brought_by(one) {
                    let known = names.0.entry(one.into.clone()).or_default();
                    grew |= known.insert(name);
                }
            }
            if !grew {
                return names;
            }
        }
    }

    /// The names in a source, in all the modules written in it.
    pub(super) fn in_source(&self, source: &Source) -> BTreeSet<String> {
        uses_of(source)
            .iter()
            .filter_map(|one| self.0.get(&one.into))
            .flatten()
            .cloned()
            .collect()
    }

    /// The names of untyped types that a `use` brings its module, by what is known so far.
    fn brought_by(&self, one: &Use) -> Vec<String> {
        let there: Vec<&str> = match &one.origin {
            Origin::SerdeJson => UNTYPED.to_vec(),
            Origin::Module(module) => {
                let known = self.0.get(module).into_iter().flatten();
                known.map(String::as_str).collect()
            }
        };
        match &one.name {
            None => there.into_iter().map(str::to_owned).collect(),
            Some((name, here)) if there.contains(&name.as_str()) => vec![here.clone()],
            Some(_) => Vec::new(),
        }
    }
}

/// Where a `use` imports from.
enum Origin {
    SerdeJson,
    /// The module of this path. It may be none of the workspace, which knows no names.
    Module(Vec<String>),
}

/// One name that a module imports, or every name of another.
struct Use {
    /// The module that imports.
    into: Vec<String>,
    origin: Origin,
    /// The name there and the name here; `None` for every name (`*`).
    name: Option<(String, String)>,
}

/// What a source imports, in its module and in those written in it.
fn uses_of(source: &Source) -> Vec<Use> {
    let mut uses = Uses {
        module: source.module.clone(),
        path: Vec::new(),
        found: Vec::new(),
    };
    uses.visit_file(&source.syntax);
    uses.found
}

struct Uses {
    /// The module that is read.
    module: Vec<String>,
    /// The path before the part of the `use` that is read.
    path: Vec<String>,
    found: Vec<Use>,
}

impl Uses {
    fn add(&mut self, name: Option<(String, String)>) {
        self.found.push(Use {
            into: self.module.clone(),
            origin: self.origin(),
            name,
        });
    }

    fn origin(&self) -> Origin {
        if self.path.iter().any(|part| part == "serde_json") {
            return Origin::SerdeJson;
        }
        let mut module = self.module.clone();
        for part in &self.path {
            match part.as_str() {
                "crate" => module.truncate(1),
                "self" => {}
                "super" => {
                    module.pop();
                }
                name if CRATES.iter().any(|(of_ours, _)| *of_ours == name) => {
                    module = vec![name.to_owned()];
                }
                name => module.push(name.to_owned()),
            }
        }
        Origin::Module(module)
    }
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.module.push(item.ident.to_string());
        visit::visit_item_mod(self, item);
        self.module.pop();
    }

    fn visit_use_path(&mut self, path: &'ast syn::UsePath) {
        self.path.push(path.ident.to_string());
        visit::visit_use_path(self, path);
        self.path.pop();
    }

    fn visit_use_name(&mut self, name: &'ast syn::UseName) {
        let name = name.ident.to_string();
        self.add(Some((name.clone(), name)));
    }

    fn visit_use_rename(&mut self, name: &'ast syn::UseRename) {
        self.add(Some((name.ident.to_string(), name.rename.to_string())));
    }

    fn visit_use_glob(&mut self, _: &'ast syn::UseGlob) {
        self.add(None);
    }
}

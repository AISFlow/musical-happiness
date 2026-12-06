//! `cargo xtask check`, in the step "layers": a plan's tier read outside the plans.
//!
//! What an organization may use is data (`entitlement_tiers`, `org_entitlements`),
//! resolved in one place into `Entitlements` within the server's limits. Code that asks
//! which tier an organization is on, to decide what it may do, puts a plan back into the
//! code, where nobody who changes the data sees it. The guard refuses a variant of the
//! tier (`Tier::Team`, `<Tier>::Team`) in an expression, a pattern or a macro, and an
//! import of the variants, in the production Rust of every crate but the plans' own
//! modules (`crates/{model,store}/src/entitlements*`), by the type's name or any other
//! the workspace gives it (`use … as`, `type … =`). The tier as a value (`Tier::as_str`,
//! a field of the type `Tier`) passes, and so does the word of one (`"team"`): only the
//! types tell it from any other word, and the guard reads syntax.

use std::collections::BTreeSet;

use anyhow::Result;
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;

pub(crate) const GUARD: Guard = Guard {
    name: "a tier read outside the plans",
    switch: Switch::On,
    fix: "ask what the plan lets (`Entitlements`, a `Capability`), resolved in \
          `crates/{model,store}/src/entitlements*`, instead of which tier it is",
};

/// The variants of `fvoci_model::Tier`.
const VARIANTS: [&str; 4] = ["Free", "Edu", "Team", "Enterprise"];

/// The plans' own modules, where a tier is matched and compared: a file of the name
/// with `.rs`, or a file under the directory of the name.
const PLANS: [&str; 2] = [
    "crates/model/src/entitlements",
    "crates/store/src/entitlements",
];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let every: Vec<&Source> = workspace.rust()?.iter().collect();
    let names = tier_names(&every);
    let sources: Vec<&Source> = every
        .into_iter()
        .filter(|source| !is_plans(&source.file))
        .collect();
    let places = sources
        .iter()
        .flat_map(|source| find(source, &names))
        .collect();
    Ok((format!("{} sources", sources.len()), places))
}

fn is_plans(file: &str) -> bool {
    PLANS.iter().any(|plans| {
        file.strip_prefix(plans)
            .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
    })
}

/// The places of a source that name a tier, by any of `names`.
pub(crate) fn find(source: &Source, names: &BTreeSet<String>) -> Vec<Place> {
    let mut finder = Finder {
        names,
        lines: BTreeSet::new(),
    };
    finder.visit_file(&source.syntax);
    finder
        .lines
        .into_iter()
        .map(|line| Place::new(&source.file, line, "a tier named"))
        .collect()
}

/// The names the sources give the type `Tier`: its own, what `use … Tier as …` and
/// `use … Tier::{self as …}` rename it to, and `type … = …Tier;`, in any of them.
fn tier_names(sources: &[&Source]) -> BTreeSet<String> {
    struct Renames(BTreeSet<String>);
    impl Renames {
        /// The renames of `self` under `use … Tier::`.
        fn selves(&mut self, tree: &syn::UseTree) {
            match tree {
                syn::UseTree::Rename(rename) if rename.ident == "self" => {
                    self.0.insert(rename.rename.to_string());
                }
                syn::UseTree::Group(group) => group.items.iter().for_each(|tree| self.selves(tree)),
                _ => {}
            }
        }
    }
    impl<'ast> Visit<'ast> for Renames {
        fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
            if rename.ident == "Tier" {
                self.0.insert(rename.rename.to_string());
            }
        }

        fn visit_use_path(&mut self, path: &'ast syn::UsePath) {
            if path.ident == "Tier" {
                self.selves(&path.tree);
            }
            visit::visit_use_path(self, path);
        }

        fn visit_item_type(&mut self, alias: &'ast syn::ItemType) {
            if let syn::Type::Path(aliased) = &*alias.ty
                && aliased
                    .path
                    .segments
                    .last()
                    .is_some_and(|last| last.ident == "Tier")
            {
                self.0.insert(alias.ident.to_string());
            }
        }
    }
    let mut renames = Renames(BTreeSet::from(["Tier".to_owned()]));
    for source in sources {
        renames.visit_file(&source.syntax);
    }
    renames.0
}

struct Finder<'names> {
    /// The names of the type `Tier`.
    names: &'names BTreeSet<String>,
    /// The lines where a tier is named.
    lines: BTreeSet<usize>,
}

impl Finder<'_> {
    fn is_tier(&self, ident: &impl ToString) -> bool {
        self.names.contains(&ident.to_string())
    }

    /// The tokens of a macro, which syn does not parse: `Tier :: Team` among them.
    fn tokens(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (at, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Ident(ident) if self.is_tier(ident) => {
                    let named = matches!(
                        (trees.get(at + 1), trees.get(at + 2), trees.get(at + 3)),
                        (
                            Some(TokenTree::Punct(first)),
                            Some(TokenTree::Punct(second)),
                            Some(TokenTree::Ident(variant)),
                        ) if first.as_char() == ':'
                            && second.as_char() == ':'
                            && VARIANTS.iter().any(|name| variant == name)
                    );
                    if named {
                        self.lines.insert(ident.span().start().line);
                    }
                }
                _ => {}
            }
        }
    }

    /// An import through the type `Tier` of its variants (`Tier::Team`, `Tier::*`); not of
    /// the type alone (`Tier::{self}`).
    fn use_tree(&mut self, tree: &syn::UseTree) {
        fn names_a_variant(tree: &syn::UseTree) -> bool {
            match tree {
                syn::UseTree::Name(name) => VARIANTS.iter().any(|variant| name.ident == variant),
                syn::UseTree::Rename(rename) => {
                    VARIANTS.iter().any(|variant| rename.ident == variant)
                }
                syn::UseTree::Glob(_) => true,
                syn::UseTree::Group(group) => group.items.iter().any(names_a_variant),
                syn::UseTree::Path(_) => false,
            }
        }
        match tree {
            syn::UseTree::Path(path) if self.is_tier(&path.ident) => {
                if names_a_variant(&path.tree) {
                    self.lines.insert(path.span().start().line);
                }
            }
            syn::UseTree::Path(path) => self.use_tree(&path.tree),
            syn::UseTree::Group(group) => {
                for tree in &group.items {
                    self.use_tree(tree);
                }
            }
            _ => {}
        }
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments: Vec<&syn::PathSegment> = path.segments.iter().collect();
        for pair in segments.windows(2) {
            if self.is_tier(&pair[0].ident) && VARIANTS.iter().any(|name| pair[1].ident == name) {
                self.lines.insert(pair[1].ident.span().start().line);
            }
        }
        visit::visit_path(self, path);
    }

    /// `<Tier>::Team`: a variant through the type as a qualified self.
    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if let Some(qself) = &path.qself
            && let syn::Type::Path(of) = &*qself.ty
            && of
                .path
                .segments
                .last()
                .is_some_and(|last| self.is_tier(&last.ident))
            && let Some(variant) = path.path.segments.iter().nth(qself.position)
            && VARIANTS.iter().any(|name| variant.ident == name)
        {
            self.lines.insert(variant.ident.span().start().line);
        }
        visit::visit_expr_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        self.tokens(mac.tokens.clone());
        visit::visit_macro(self, mac);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.use_tree(&item.tree);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(file: &str, text: &str) -> Source {
        let module = vec!["fvoci_server".to_owned(), "probe".to_owned()];
        Source::parse(file, module, text.to_owned()).expect("the probe parses")
    }

    fn found(text: &str) -> Vec<usize> {
        let source = probe("crates/server/src/probe.rs", text);
        let names = tier_names(&[&source]);
        find(&source, &names)
            .iter()
            .map(|place| place.line)
            .collect()
    }

    #[test]
    fn a_tier_matched_compared_or_imported_is_found() {
        let text = "use fvoci_model::Tier;\n\
                    use fvoci_model::Tier::{Free, Team};\n\
                    use fvoci_model::Tier as Plan;\n\
                    fn a(tier: Tier) -> bool {\n\
                        match tier { Tier::Team => true, _ => false }\n\
                    }\n\
                    fn b(tier: Tier) -> bool { tier == fvoci_model::Tier::Enterprise }\n\
                    fn c(tier: Tier) -> bool { matches!(tier, Tier::Free | Tier::Edu) }\n\
                    fn d(tier: Plan) -> bool { tier == Plan::Edu }\n";
        assert_eq!(found(text), [2, 5, 7, 8, 9]);
    }

    #[test]
    fn a_tier_through_an_alias_or_a_qualified_self_is_found() {
        let text = "type Paid = fvoci_model::Tier;\n\
                    use fvoci_model::Tier::{self as Level};\n\
                    fn a(tier: Paid) -> bool { tier == Paid::Team }\n\
                    fn b(tier: Tier) -> bool { tier == <Tier>::Enterprise }\n\
                    fn c(tier: Tier) -> bool { match tier { <Tier>::Free => true, _ => false } }\n\
                    fn d(tier: Level) -> bool { tier == Level::Edu }\n\
                    use fvoci_model::Tier::*;\n";
        assert_eq!(found(text), [3, 4, 5, 6, 7]);
    }

    /// A rename made in one file and used in another is the type's name in both.
    #[test]
    fn a_rename_of_another_file_is_found() {
        let renaming = probe(
            "crates/server/src/renames.rs",
            "pub use fvoci_model::Tier as PlanTier;\n",
        );
        let using = probe(
            "crates/server/src/probe.rs",
            "use crate::renames::PlanTier;\n\
             fn a(tier: PlanTier) -> bool { tier == PlanTier::Team }\n",
        );
        let names = tier_names(&[&renaming, &using]);
        let lines: Vec<usize> = find(&using, &names)
            .iter()
            .map(|place| place.line)
            .collect();
        assert_eq!(lines, [2]);
    }

    /// The variants the guard knows are the type's, read from where it is declared.
    #[test]
    fn the_variants_are_those_of_the_type() {
        let file = crate::workspace_root().join("crates/model/src/entitlements.rs");
        let text = std::fs::read_to_string(file).expect("the plans' module is readable");
        let syntax = syn::parse_file(&text).expect("it parses");
        let declared: Vec<String> = syntax
            .items
            .iter()
            .find_map(|item| match item {
                syn::Item::Enum(declared) if declared.ident == "Tier" => Some(declared),
                _ => None,
            })
            .expect("`enum Tier` is declared there")
            .variants
            .iter()
            .map(|variant| variant.ident.to_string())
            .collect();
        assert_eq!(declared, VARIANTS);
    }

    #[test]
    fn the_tier_as_a_value_passes() {
        let text = "use fvoci_model::{Tier, OrgUsage};\n\
                    use fvoci_model::Tier::{self};\n\
                    struct View { tier: Tier }\n\
                    fn a(tier: Option<Tier>) -> Option<&'static str> { tier.map(Tier::as_str) }\n\
                    fn b(usage: &OrgUsage) -> String { format!(\"{}\", usage.tier) }\n";
        assert_eq!(found(text), Vec::<usize>::new());
    }

    #[test]
    fn the_plans_own_modules_are_where_a_tier_is_read() {
        for file in [
            "crates/model/src/entitlements.rs",
            "crates/model/src/entitlements/wire.rs",
            "crates/store/src/entitlements/plans.rs",
        ] {
            assert!(is_plans(file), "{file}");
        }
        for file in [
            "crates/model/src/entitlements_more.rs",
            "crates/server/src/app/plans.rs",
            "crates/store/src/board_forms/intake.rs",
        ] {
            assert!(!is_plans(file), "{file}");
        }
    }
}

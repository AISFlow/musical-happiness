//! `cargo xtask check`, in the step "layers": untyped JSON in the shapes of the domain.
//!
//! A `serde_json::Value` in a signature or a field is a dictionary on the side: every
//! reader has to know its keys, and the compiler checks none of them. In the model, the
//! store, and the server's `api` and `app`, the guard refuses `serde_json`'s `Value`,
//! `Map` and `RawValue` in what other code is handed ([`Shape`]): the parameters and the
//! result of a function that is not private, every field of a struct or an enum, and a
//! type alias. A payload that is JSON by nature (a document of the client's, a body of
//! the protocol) is held by a named newtype, a struct of one unnamed field, which the
//! guard lets pass: its name says what the JSON is, and the type is where its bounds are
//! checked.
//!
//! The functions of an `impl Trait for Type` have the signatures the trait gives them, but
//! its associated types and the arguments of the trait are the type's own choice
//! (`type Output = Value`, `AsRef<Value>`), and are refused as well. The newtypes of the
//! JSON a file holds may choose them: that is how the JSON is taken out and put in.
//!
//! The types are known by the names a module imports them under, from `serde_json` or
//! from another module that has them ([`Names`]).

mod names;

use std::collections::BTreeSet;

use anyhow::Result;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;
use names::Names;

pub(crate) const GUARD: Guard = Guard {
    name: "untyped JSON in signatures",
    switch: Switch::On,
    fix: "give the JSON a struct or an enum, or hold a payload that is JSON by nature in a \
          named newtype (`struct Payload(serde_json::Value);`)",
};

/// The modules whose shapes are checked.
const MODULES: [&[&str]; 4] = [
    &["fvoci_model"],
    &["fvoci_store"],
    &["fvoci_server", "api"],
    &["fvoci_server", "app"],
];

/// The types of `serde_json` that hold JSON of any shape.
const UNTYPED: [&str; 3] = ["Value", "Map", "RawValue"];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let sources = workspace.rust()?;
    let names = Names::of(sources);
    let checked: Vec<&Source> = sources
        .iter()
        .filter(|source| MODULES.iter().any(|module| source.is_in(module)))
        .collect();
    let places = checked
        .iter()
        .flat_map(|source| find(source, names.in_source(source)))
        .collect();
    Ok((format!("{} sources", checked.len()), places))
}

/// The places of a source that hand untyped JSON on, whose types it knows by `names`.
fn find(source: &Source, names: BTreeSet<String>) -> Vec<Place> {
    let mut newtypes = Newtypes {
        names: &names,
        found: BTreeSet::new(),
    };
    newtypes.visit_file(&source.syntax);
    let newtypes = newtypes.found;
    let mut finder = Finder {
        names,
        newtypes,
        found: Vec::new(),
        within: Within::Type,
    };
    finder.visit_file(&source.syntax);
    finder
        .found
        .into_iter()
        .map(|(line, shape)| Place::new(&source.file, line, format!("serde_json in {shape}")))
        .collect()
}

fn is_untyped(name: &syn::Ident) -> bool {
    UNTYPED.iter().any(|untyped| name == untyped)
}

/// Where untyped JSON was handed on.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Parameter,
    Result,
    Field,
    Alias,
    AssociatedType,
    TraitArgument,
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Self::Parameter => "a parameter of a function that is not private",
            Self::Result => "the result of a function that is not private",
            Self::Field => "a field",
            Self::Alias => "a type alias",
            Self::AssociatedType => "an associated type of a trait that a type implements",
            Self::TraitArgument => "an argument of a trait that a type implements",
        }
    }
}

/// What the items of an `impl` block are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    /// The type itself, which gives its functions their signatures.
    Type,
    /// A trait, which gives the functions theirs; the type chooses the associated types.
    Trait,
    /// A trait on a newtype of JSON, which may hand its JSON on.
    TraitOfNewtype,
}

/// Looks for the untyped types in what it visits.
struct Untyped<'names> {
    /// The names the file knows the untyped types by.
    names: &'names BTreeSet<String>,
    found: bool,
}

impl Untyped<'_> {
    fn in_type(ty: &syn::Type, names: &BTreeSet<String>) -> bool {
        let found = false;
        let mut looked = Untyped { names, found };
        looked.visit_type(ty);
        looked.found
    }

    fn in_path(path: &syn::Path, names: &BTreeSet<String>) -> bool {
        let found = false;
        let mut looked = Untyped { names, found };
        looked.visit_path(path);
        looked.found
    }
}

impl<'ast> Visit<'ast> for Untyped<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments: Vec<&syn::Ident> =
            path.segments.iter().map(|segment| &segment.ident).collect();
        let qualified = segments.first().is_some_and(|first| *first == "serde_json")
            && segments.last().is_some_and(|last| is_untyped(last));
        let imported =
            segments.len() == 1 && self.names.iter().any(|name| segments[0] == name.as_str());
        self.found |= qualified || imported;
        visit::visit_path(self, path);
    }
}

/// The type of the one unnamed field of a struct that has no other.
fn newtype_of(item: &syn::ItemStruct) -> Option<&syn::Type> {
    match &item.fields {
        syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1 => Some(&fields.unnamed[0].ty),
        _ => None,
    }
}

/// Collects the newtypes of a file that hold untyped JSON.
struct Newtypes<'names> {
    names: &'names BTreeSet<String>,
    found: BTreeSet<String>,
}

impl<'ast> Visit<'ast> for Newtypes<'_> {
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        if newtype_of(item).is_some_and(|ty| Untyped::in_type(ty, self.names)) {
            self.found.insert(item.ident.to_string());
        }
    }
}

struct Finder {
    /// The names the file knows the untyped types by.
    names: BTreeSet<String>,
    /// The newtypes of the file that hold untyped JSON.
    newtypes: BTreeSet<String>,
    found: Vec<(usize, &'static str)>,
    within: Within,
}

impl Finder {
    fn ty(&mut self, ty: &syn::Type, shape: Shape) {
        if Untyped::in_type(ty, &self.names) {
            self.found.push((ty.span().start().line, shape.name()));
        }
    }

    /// Whether `ty` is a newtype of the file that holds untyped JSON, or a borrow of one.
    fn is_newtype(&self, ty: &syn::Type) -> bool {
        match ty {
            syn::Type::Reference(borrowed) => self.is_newtype(&borrowed.elem),
            syn::Type::Path(path) => {
                path.path.segments.len() == 1
                    && self
                        .newtypes
                        .contains(&path.path.segments[0].ident.to_string())
            }
            _ => false,
        }
    }

    fn signature(&mut self, signature: &syn::Signature) {
        for input in &signature.inputs {
            if let syn::FnArg::Typed(typed) = input {
                self.ty(&typed.ty, Shape::Parameter);
            }
        }
        if let syn::ReturnType::Type(_, ty) = &signature.output {
            self.ty(ty, Shape::Result);
        }
    }

    fn fields(&mut self, fields: &syn::Fields) {
        for field in fields {
            self.ty(&field.ty, Shape::Field);
        }
    }
}

fn is_private(visibility: &syn::Visibility) -> bool {
    matches!(visibility, syn::Visibility::Inherited)
}

impl<'ast> Visit<'ast> for Finder {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !is_private(&item.vis) {
            self.signature(&item.sig);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let outer = self.within;
        self.within = match &item.trait_ {
            None => Within::Type,
            Some(_) if self.is_newtype(&item.self_ty) => Within::TraitOfNewtype,
            Some((path, _)) => {
                if Untyped::in_path(path, &self.names) {
                    let line = path.span().start().line;
                    self.found.push((line, Shape::TraitArgument.name()));
                }
                Within::Trait
            }
        };
        visit::visit_item_impl(self, item);
        self.within = outer;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        if self.within == Within::Type && !is_private(&item.vis) {
            self.signature(&item.sig);
        }
    }

    fn visit_impl_item_type(&mut self, item: &'ast syn::ImplItemType) {
        if self.within == Within::Trait {
            self.ty(&item.ty, Shape::AssociatedType);
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if !is_private(&item.vis) {
            for inner in &item.items {
                if let syn::TraitItem::Fn(function) = inner {
                    self.signature(&function.sig);
                }
            }
        }
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        if newtype_of(item).is_none() {
            self.fields(&item.fields);
        }
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        for variant in &item.variants {
            self.fields(&variant.fields);
        }
    }

    fn visit_item_type(&mut self, item: &'ast syn::ItemType) {
        self.ty(&item.ty, Shape::Alias);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a probe that passes finds.
    const NONE: [String; 0] = [];

    fn places(text: &str) -> Vec<String> {
        places_of(&[("crates/model/src/probe.rs", &["fvoci_model", "probe"], text)])
    }

    /// The places in sources given by their file, module and text.
    fn places_of(sources: &[(&str, &[&str], &str)]) -> Vec<String> {
        let sources: Vec<Source> = sources
            .iter()
            .map(|(file, module, text)| {
                let module = module.iter().map(|&name| name.to_owned()).collect();
                Source::parse(file, module, (*text).to_owned()).expect("the probe parses")
            })
            .collect();
        let names = Names::of(&sources);
        let found = sources
            .iter()
            .flat_map(|source| find(source, names.in_source(source)));
        found.map(|place| place.to_string()).collect()
    }

    #[test]
    fn untyped_json_in_a_shape_is_refused() {
        let cases = [
            ("pub fn a(value: serde_json::Value) {}", "a parameter"),
            (
                "pub(crate) fn a() -> Option<serde_json::Value> { None }",
                "the result",
            ),
            (
                "use serde_json::Value;\npub struct A {\n    pub data: Value,\n}",
                "a field",
            ),
            (
                "use serde_json::{Map, Value as Json};\nstruct A(Json, u8);",
                "a field",
            ),
            (
                "enum A { B { data: serde_json::Map<String, serde_json::Value> } }",
                "a field",
            ),
            ("pub type Json = serde_json::Value;", "a type alias"),
            (
                "struct A;\nimpl A { pub fn a(&self) -> serde_json::Value { todo!() } }",
                "the result",
            ),
            (
                "pub trait T { fn a(&self, v: &serde_json::value::RawValue); }",
                "a parameter",
            ),
        ];
        for (text, shape) in cases {
            let found = places(text);
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert!(
                found[0].starts_with("crates/model/src/probe.rs:")
                    && found[0].contains(&format!("serde_json in {shape}")),
                "{text}: {found:?}"
            );
        }
    }

    #[test]
    fn a_named_newtype_private_code_and_trait_impls_pass() {
        for text in [
            "pub struct Payload(pub serde_json::Value);",
            "fn private(value: serde_json::Value) -> serde_json::Value { value }",
            "impl serde::Serialize for A { fn serialize(&self, v: serde_json::Value) {} }",
            "pub fn a() { let value: serde_json::Value = serde_json::json!({}); }",
            "use other::Value;\npub fn a(value: Value) {}",
            "#[cfg(test)]\nmod tests { pub fn a(value: serde_json::Value) {} }",
        ] {
            assert_eq!(places(text), NONE, "{text}");
        }
    }

    /// What a type of several fields chooses for a trait, and the same on a newtype.
    #[test]
    fn the_json_a_type_chooses_for_a_trait_is_refused_except_of_a_newtype() {
        let output = "an associated type of a trait";
        let argument = "an argument of a trait";
        let cases = [
            (
                "impl std::ops::Index<&str> for A {\n    type Output = serde_json::Value;\n}",
                output,
            ),
            (
                "impl IntoIterator for A { type Item = serde_json::Value; type IntoIter = B; }",
                output,
            ),
            (
                "impl<'a> IntoIterator for &'a A { type Item = (&'a str, &'a serde_json::Value); }",
                output,
            ),
            ("impl AsRef<serde_json::Value> for A {}", argument),
            ("impl From<serde_json::Map<String, B>> for A {}", argument),
        ];
        for (text, shape) in cases {
            let of_fields = places(&format!("struct A {{ id: u8, name: B }}\n{text}"));
            assert_eq!(of_fields.len(), 1, "{text}: {of_fields:?}");
            assert!(
                of_fields[0].contains(&format!("serde_json in {shape}")),
                "{text}: {of_fields:?}"
            );
            let of_a_newtype = places(&format!("struct A(serde_json::Value);\n{text}"));
            assert_eq!(of_a_newtype, NONE, "{text}");
            for other in ["struct A(u8);", "struct A(serde_json::Value, u8);", ""] {
                let found = places(&format!("{other}\n{text}"));
                assert!(
                    found.iter().any(|place| place.contains(shape)),
                    "{other} {text}: {found:?}"
                );
            }
        }
    }

    #[test]
    fn a_type_imported_from_a_module_that_has_it_is_known() {
        let parent = "use serde_json::{Map, Value as Json};";
        let child = |import: &str| {
            let text = format!("use {import};\npub fn a(value: &Json) {{}}");
            places_of(&[
                ("a.rs", &["fvoci_server", "app", "a"], parent),
                (
                    "a/b.rs",
                    &["fvoci_server", "app", "a", "b"],
                    "use super::Json;",
                ),
                ("a/b/c.rs", &["fvoci_server", "app", "a", "b", "c"], &text),
            ])
        };
        for import in [
            "super::Json",
            "super::super::{Archive, Json}",
            "super::super::*",
            "crate::app::a::Json",
            "crate::app::a::b::Json",
            "super::super::Map as Json",
            "fvoci_server::app::a::Json",
        ] {
            let found = child(import);
            assert_eq!(found.len(), 1, "{import}: {found:?}");
            assert!(found[0].starts_with("a/b/c.rs:2"), "{import}: {found:?}");
        }
        for import in [
            "super::Map as Json",
            "crate::app::Json",
            "super::super::Archive as Json",
        ] {
            let found = child(import);
            assert_eq!(found, NONE, "{import}");
        }
    }
}

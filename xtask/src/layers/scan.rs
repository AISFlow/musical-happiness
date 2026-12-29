//! Reads Rust source and lists what it names: the paths it writes, resolved to where
//! they lead, the names it gives to paths, and the handles it reaches through.
//!
//! The reading is of the text alone, without types. What it sees and what it cannot see
//! is said at [`read_source`].

mod reader;

use anyhow::{Result, anyhow};
use proc_macro2::TokenStream;
use reader::{Reader, read_handles};

/// Something a module names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    /// The line it is written on, from 1.
    pub(crate) line: usize,
    /// The module the code is in, inline modules included: `fvoci_server::api::tests`.
    pub(crate) module: String,
    /// What is named.
    pub(crate) target: Target,
}

/// What a [`Reference`] names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// An item by its path, as `use` or a call writes it.
    Path {
        /// The path, made absolute: `fvoci_store::Store`, `fvoci_server::ws::Hub`.
        /// Where its first name is one the file gave with `use` or `type`, it starts
        /// with that name (`fvoci_server::api::Database::connect`).
        path: String,
        /// Whether the first name is none the file knows, so that the path is kept as
        /// written: it starts at another crate, at a local, or at a name that an
        /// import of everything (`use super::*`) brought in.
        open: bool,
    },
    /// A handle taken from a value: `.store()` or the field `.store`, with the method
    /// called on it where there is one (`.store().get_block`).
    Handle {
        /// The name of the accessor or the field.
        name: String,
        /// How the code reads, without the receiver and the arguments.
        written: String,
    },
    /// `include!`: code of this module that is in a file the reading does not open.
    Included,
}

/// A name a module gives to a path, with `use` or `type`: `fvoci_server::app::Database`
/// for `fvoci_store::Store`. Whoever names the first names the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Alias {
    pub(crate) name: String,
    pub(crate) target: String,
    /// Whether the name is given inside the body of a function, and so only there.
    pub(crate) in_body: bool,
}

/// A module that a file declares and keeps in another file (`mod name;`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declared {
    /// The module's path: `fvoci_server::api::contract`.
    pub(crate) module: Vec<String>,
    /// The inline modules between the file and the declaration, outermost first.
    pub(crate) inline_parents: Vec<String>,
    /// The value of `#[path = "…"]`, if the declaration has one.
    pub(crate) path_attribute: Option<String>,
}

/// What one file holds.
#[derive(Debug, Default)]
pub(crate) struct Source {
    pub(crate) references: Vec<Reference>,
    pub(crate) aliases: Vec<Alias>,
    pub(crate) declared: Vec<Declared>,
    /// The modules the file holds: its own, and the inline ones (`mod name { … }`)
    /// that are not written inside the body of a function.
    pub(crate) modules: Vec<String>,
    /// The modules the file declares, inline or not, that are not there everywhere
    /// their name may be written: under a condition (`#[cfg(…)]`), or inside the body
    /// of a function.
    pub(crate) conditional: Vec<String>,
}

/// Reads the source of the module `module` (its path from the crate's name on).
///
/// Seen: every path in `use` (renamed, grouped, globbed), in expressions, types,
/// patterns, bounds and attributes, a path written as the text of an attribute's
/// argument (`#[serde(with = "a::b")]`), and what reads like a path among the tokens of
/// a macro. `crate`, `self`, `super`, the modules declared in the file and the names
/// the file gives with `use` and `type` are resolved, a name used alone included
/// (`Store`, after `use fvoci_store::Store`); an inline module also sees those of the
/// modules around it, as a test module does through `use super::*`. A handle is seen as
/// `.name()` without arguments or as the field `.name`, anywhere in the file, macros
/// included.
///
/// Not seen: a type that arrives without being named, as the result of a function or
/// inside another type; a handle kept in a variable and used from there, taken out of
/// a struct by a pattern, or reached under another name; code that a macro writes.
///
/// # Errors
///
/// Fails if the source is not Rust that parses.
pub(crate) fn read_source(module: &[String], source: &str, handles: &[&str]) -> Result<Source> {
    let file = syn::parse_file(source).map_err(|error| {
        let line = error.span().start().line;
        anyhow::Error::new(error).context(format!("line {line}"))
    })?;
    let mut reader = Reader::default();
    reader.modules.push(module.join("::"));
    reader.read_items(module.to_vec(), &file.items, &file.attrs);
    let tokens: TokenStream = source
        .parse()
        .map_err(|error| anyhow!("the tokens do not read: {error}"))?;
    let mut read = reader.finish();
    read_handles(tokens, handles, &module.join("::"), &mut read.references);
    read.references.sort_by_key(|reference| reference.line);
    Ok(read)
}

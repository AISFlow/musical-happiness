//! Measures one Rust source: the lines of the file and of every function in it.

use anyhow::{Context as _, Result};
use proc_macro2::{Spacing, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use super::{
    DIRECTORIES, Length, Measured, Subject, TEST_MODULE, has_test_limits, is_example_file,
    is_test_file,
};
use crate::files;

/// The length of the file `file` and of the functions written in it.
///
/// A function is measured from the line of its `fn` to the line of its closing brace,
/// with everything in between: comments, empty lines, closures, and the functions
/// inside it, which are measured on their own as well.
///
/// Not measured as functions: a function written inside the call or the definition of
/// a macro, and a closure that is no part of a function (the value of a `static`).
/// Their lines count in the file.
///
/// Refused, whatever the lengths: `rustfmt::skip`, under which a line holds as much as
/// one likes; code that is in a file the measure does not open (`include!`, by whatever
/// path or name it is called and inside the tokens of another macro as well; a module
/// kept by `#[path]` in a file that is no `.rs`, or outside the directories that are
/// measured, be it one of tests); and, outside the test directory of a
/// crate, what would take the limit of tests without being tests: a module named
/// `tests` that is not `#[cfg(test)]`, another module kept in a file `tests.rs`, code kept
/// by `#[path]` among the tests or the examples (see [`Meter::refuse_kept`]), and a
/// function, a type or a trait named `tests`. A `#[path]` is read inside `#[cfg_attr(…)]`
/// as well, and a module is `#[cfg(test)]` only if its condition cannot hold without
/// `test` ([`holds_only_in_tests`]).
///
/// # Errors
///
/// Fails if the source is not Rust that parses, or if one of its lines ends with a
/// carriage return alone.
pub(crate) fn measure_source(file: &str, source: &str) -> Result<Measured> {
    let parsed = syn::parse_file(source).map_err(|error| {
        let line = error.span().start().line;
        anyhow::Error::new(error).context(format!("line {line}"))
    })?;
    // A line ends with a line feed; a lone carriage return would hide the ones after.
    if source.replace("\r\n", "\n").contains('\r') {
        return Err(anyhow::anyhow!("a line ends with a carriage return alone"))
            .context("counting the lines");
    }
    let mut meter = Meter {
        file,
        test_names_are_free: is_test_file(file) && !file.ends_with("/tests.rs"),
        in_tests: has_test_limits(file),
        is_example: is_example_file(file),
        around: Vec::new(),
        measured: Measured {
            lengths: vec![Length {
                subject: Subject::File(file.to_owned()),
                lines: source.lines().count(),
                at: 1,
            }],
            refused: Vec::new(),
        },
    };
    meter.visit_file(&parsed);
    Ok(meter.measured)
}

struct Meter<'a> {
    file: &'a str,
    /// Whether the file is in the test directory of a crate, where everything has the
    /// limits of tests and the name `tests` decides nothing.
    test_names_are_free: bool,
    /// Whether what is being read is compiled for tests alone: all of a file that has
    /// the limits of tests, as the module that keeps it is one of tests or is refused
    /// where it is declared, and what is inside a `#[cfg(test)]` module of another file.
    in_tests: bool,
    /// Whether the file is an example of a crate, whose modules may be kept in the test
    /// directory of the crate as the tests' own are: no release holds either.
    is_example: bool,
    /// The names around the code being read: inline modules, the type of an `impl`,
    /// a trait, functions.
    around: Vec<String>,
    measured: Measured,
}

impl Meter<'_> {
    fn measure(&mut self, signature: &syn::Signature, body: &syn::Block) {
        let first = signature.fn_token.span.start().line;
        let last = body.brace_token.span.close().start().line;
        let mut name = self.around.clone();
        name.push(signature.ident.unraw().to_string());
        self.measured.lengths.push(Length {
            subject: Subject::Function {
                file: self.file.to_owned(),
                name: name.join("::"),
            },
            lines: last.saturating_sub(first) + 1,
            at: first,
        });
    }

    /// Reads what is inside something named `name`.
    fn inside(&mut self, name: String, read: impl FnOnce(&mut Self)) {
        self.around.push(name);
        read(self);
        self.around.pop();
    }

    /// Refuses the name of the test module on something that is no test module.
    fn keep_for_tests(&mut self, what: &str, name: &proc_macro2::Ident) {
        if name.unraw() == TEST_MODULE && !self.test_names_are_free {
            self.measured.refused.push(format!(
                "{}:{}: a {what} is named `{TEST_MODULE}`: the name is kept for the \
                 #[cfg(test)] module, whose functions get the limit of tests",
                self.file,
                name.span().start().line
            ));
        }
    }

    /// Refuses `include!`, called or imported under another name, on the line `line`.
    fn refuse_include(&mut self, line: usize) {
        self.measured.refused.push(format!(
            "{}:{line}: include! brings in code that is not measured. Make it a module",
            self.file
        ));
    }

    /// Refuses a file that a `#[path]` keeps the module `module` in, if the measure
    /// does not open it or would measure code in it as tests.
    ///
    /// A file under a directory `tests` has the limits of tests, and an example of a
    /// crate may keep its modules there, so code is kept neither under such a directory
    /// nor among the examples: only what is compiled for tests alone is (a
    /// `#[cfg(test)]` module, what is inside one, a file chosen by
    /// `#[cfg_attr(test, …)]`), and what the tests and the examples of a crate keep
    /// themselves. Where the file is, is asked of [`target_of`], not of the path as it
    /// is written: `tests/../ledger.rs` is beside the file that names it.
    ///
    /// A file outside the directories that are measured is opened by nothing, so no
    /// module is kept there, of code or of tests ([`is_measured`]).
    fn refuse_kept(&mut self, module: &syn::ItemMod, kept: &KeptIn) {
        let name = &module.ident;
        let kept_in = &kept.path;
        let file_name = kept_in.rsplit(['/', '\\']).next().unwrap_or(kept_in);
        let target = target_of(self.file, kept_in);
        let is_code = !(kept.for_tests || self.in_tests || self.is_example);
        let problem = if !files::is_rust(file_name) {
            format!("is kept in {kept_in}, which is no .rs file and is not measured")
        } else if file_name == "tests.rs"
            && !(kept.for_tests && name.unraw() == TEST_MODULE)
            && !self.test_names_are_free
        {
            format!(
                "is kept in a file named tests.rs, which has the limits of tests: the name \
                 is kept for the #[cfg(test)] module `{TEST_MODULE}`"
            )
        } else if is_code && has_test_limits(&target) {
            format!(
                "is kept in {kept_in}, under a directory `{TEST_MODULE}`, whose files have \
                 the limits of tests: only a #[cfg(test)] module is kept there"
            )
        } else if is_code && is_example_file(&target) {
            format!(
                "is kept in {kept_in}, among the examples of a crate, which may keep their \
                 modules among its tests: only an example or a #[cfg(test)] module is kept \
                 there"
            )
        } else if !is_measured(&target, kept_in) {
            format!(
                "is kept in {kept_in}, outside the directories that are measured ({}): its \
                 file has no limit at all",
                DIRECTORIES.join(", ")
            )
        } else {
            return;
        };
        let line = name.span().start().line;
        self.measured
            .refused
            .push(format!("{}:{line}: the module {name} {problem}", self.file));
    }
}

impl<'ast> Visit<'ast> for Meter<'_> {
    fn visit_attribute(&mut self, node: &'ast syn::Attribute) {
        let mut names = Vec::new();
        collect_names(node.to_token_stream(), &mut names);
        if names
            .windows(2)
            .any(|pair| pair[0] == "rustfmt" && pair[1] == "skip")
        {
            self.measured.refused.push(format!(
                "{}:{}: rustfmt::skip: lengths are counted in lines, so the lines are \
                 the formatter's",
                self.file,
                node.span().start().line
            ));
        }
        visit::visit_attribute(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // `std::include!`, `core::include!` and `::std::include!` are the one macro, and
        // so is one inside the call or the definition of another macro, whose tokens
        // are not parsed.
        let called = node.path.segments.last();
        if called.is_some_and(|segment| segment.ident.unraw() == INCLUDE)
            || calls_include(node.tokens.clone())
        {
            self.refuse_include(node.bang_token.span.start().line);
        }
        visit::visit_macro(self, node);
    }

    fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
        // Under another name the calls would not be seen.
        if node.ident.unraw() == INCLUDE {
            self.refuse_include(node.ident.span().start().line);
        }
        visit::visit_use_rename(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let of_tests = is_for_tests(&node.attrs);
        if !of_tests {
            self.keep_for_tests("module that is not #[cfg(test)]", &node.ident);
        }
        for mut kept in kept_paths(&node.attrs) {
            kept.for_tests |= of_tests;
            self.refuse_kept(node, &kept);
        }
        let around = self.in_tests;
        self.in_tests = around || of_tests;
        self.inside(node.ident.unraw().to_string(), |meter| {
            visit::visit_item_mod(meter, node);
        });
        self.in_tests = around;
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        let of = type_name(&node.self_ty);
        if of == TEST_MODULE && !self.test_names_are_free {
            self.measured.refused.push(format!(
                "{}:{}: a type is named `{TEST_MODULE}`: the name is kept for the \
                 #[cfg(test)] module, whose functions get the limit of tests",
                self.file,
                node.impl_token.span.start().line
            ));
        }
        // `<Type as Trait<Argument>>`, so that the `from` of one conversion is not
        // taken for the `from` of another.
        let name = match &node.trait_ {
            Some((path, _)) => format!("<{of} as {}>", without_spaces(path)),
            None => of,
        };
        self.inside(name, |meter| visit::visit_item_impl(meter, node));
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.keep_for_tests("trait", &node.ident);
        self.inside(node.ident.unraw().to_string(), |meter| {
            visit::visit_item_trait(meter, node);
        });
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.keep_for_tests("type", &node.ident);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.keep_for_tests("type", &node.ident);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.keep_for_tests("function", &node.sig.ident);
        self.measure(&node.sig, &node.block);
        self.inside(node.sig.ident.unraw().to_string(), |meter| {
            visit::visit_item_fn(meter, node);
        });
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.keep_for_tests("function", &node.sig.ident);
        self.measure(&node.sig, &node.block);
        self.inside(node.sig.ident.unraw().to_string(), |meter| {
            visit::visit_impl_item_fn(meter, node);
        });
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.keep_for_tests("function", &node.sig.ident);
        if let Some(body) = &node.default {
            self.measure(&node.sig, body);
        }
        self.inside(node.sig.ident.unraw().to_string(), |meter| {
            visit::visit_trait_item_fn(meter, node);
        });
    }
}

/// Whether the attributes of a module keep it for tests alone: one of them is a
/// `#[cfg(…)]` whose condition holds only where tests are compiled.
fn is_for_tests(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .parse_args::<syn::Meta>()
                .is_ok_and(|condition| holds_only_in_tests(&condition))
    })
}

/// Whether a `cfg` condition cannot hold without `test`: `test` itself, or an `all(…)`
/// that has such a member. What `any(…)` and `not(…)` hold is not looked into:
/// `any(test, unix)` holds in a release for Unix as well.
fn holds_only_in_tests(condition: &syn::Meta) -> bool {
    match condition {
        syn::Meta::Path(path) => path.is_ident("test"),
        syn::Meta::List(list) if list.path.is_ident("all") => {
            members_of(list).iter().flatten().any(holds_only_in_tests)
        }
        syn::Meta::List(_) | syn::Meta::NameValue(_) => false,
    }
}

/// What `all(…)` or `cfg_attr(…)` has between its parentheses, comma by comma. Each
/// member is read alone, and one that is not what an attribute holds (`true`, which a
/// condition may be) is `None`: no `test` and no `path`, and it hides none after it.
fn members_of(list: &syn::MetaList) -> Vec<Option<syn::Meta>> {
    let trees: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
    trees
        .split(|tree| matches!(tree, TokenTree::Punct(mark) if mark.as_char() == ','))
        .map(|member| syn::parse2(member.iter().cloned().collect()).ok())
        .collect()
}

/// A file that a module is kept in by `#[path]`.
struct KeptIn {
    path: String,
    /// Whether the file is read only where tests are compiled: the module is
    /// `#[cfg(test)]`, or a `#[cfg_attr(test, …)]` chooses the file.
    for_tests: bool,
}

/// The files that the attributes of a module keep it in: the `#[path]` written on it,
/// and each one inside a `#[cfg_attr(…)]`, which chooses a file for some builds.
fn kept_paths(attributes: &[syn::Attribute]) -> Vec<KeptIn> {
    fn kept_by(meta: &syn::Meta) -> Vec<KeptIn> {
        match meta {
            syn::Meta::NameValue(syn::MetaNameValue {
                path,
                value:
                    syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Str(text),
                        ..
                    }),
                ..
            }) if path.is_ident("path") => vec![KeptIn {
                path: text.value(),
                for_tests: false,
            }],
            syn::Meta::List(list) if list.path.is_ident("cfg_attr") => {
                let mut members = members_of(list).into_iter();
                let for_tests = members
                    .next()
                    .flatten()
                    .is_some_and(|condition| holds_only_in_tests(&condition));
                members
                    .flatten()
                    .flat_map(|member| kept_by(&member))
                    .map(|kept| KeptIn {
                        for_tests: kept.for_tests || for_tests,
                        ..kept
                    })
                    .collect()
            }
            _ => Vec::new(),
        }
    }
    attributes
        .iter()
        .flat_map(|attribute| kept_by(&attribute.meta))
        .collect()
}

/// The file that the `#[path]` `kept_in`, written in the file `file`, names: the path
/// read from the directory of `file`, with every `.` and every `name/..` taken out, as
/// no directory of the sources is a link. The compiler reads a `#[path]` inside an
/// inline module from a directory below that one, named after the module; the measure
/// does not, as a module named `tests` is one of tests or is refused by its name.
fn target_of(file: &str, kept_in: &str) -> String {
    let (directory, _) = file.rsplit_once('/').unwrap_or_default();
    let mut parts: Vec<&str> = if kept_in.starts_with(['/', '\\']) {
        Vec::new()
    } else {
        directory
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    };
    for part in kept_in.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// Whether the file `target` ([`target_of`]) that the `#[path]` `kept_in` names is one
/// the step measures: under one of [`DIRECTORIES`]. A path from the root of the file
/// system is under none, whatever it goes on with.
fn is_measured(target: &str, kept_in: &str) -> bool {
    let top = target.split('/').next();
    !kept_in.starts_with(['/', '\\']) && DIRECTORIES.iter().any(|directory| top == Some(directory))
}

/// The macro that brings in the code of a file the measure does not open.
const INCLUDE: &str = "include";

/// Whether `tokens`, which a macro was called or defined with, call `include!`
/// themselves, at any depth: the name, the `!` after it and what the macro is given. A
/// value of that name that is compared (`include != 0`) is no call: its `!` is the
/// first half of another mark.
fn calls_include(tokens: TokenStream) -> bool {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    trees.iter().enumerate().any(|(at, tree)| match tree {
        TokenTree::Ident(name) => {
            name.unraw() == INCLUDE
                && matches!(
                    trees.get(at + 1),
                    Some(TokenTree::Punct(mark))
                        if mark.as_char() == '!' && mark.spacing() == Spacing::Alone
                )
                && matches!(trees.get(at + 2), Some(TokenTree::Group(_)))
        }
        TokenTree::Group(group) => calls_include(group.stream()),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

/// Every name among `tokens`, at any depth, in the order they are written.
fn collect_names(tokens: TokenStream, names: &mut Vec<String>) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(name) => names.push(name.to_string()),
            TokenTree::Group(group) => collect_names(group.stream(), names),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// A trait as it is written, without the spaces the tokens are printed with.
fn without_spaces(path: &syn::Path) -> String {
    path.to_token_stream()
        .to_string()
        .split_whitespace()
        .collect()
}

/// The name of the type an `impl` is for, without its path and its arguments; `_` for a
/// type that has none (a tuple, a slice).
fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(path) => path.path.segments.last().map_or_else(
            || "_".to_owned(),
            |segment| segment.ident.unraw().to_string(),
        ),
        syn::Type::Reference(reference) => type_name(&reference.elem),
        syn::Type::Paren(inner) => type_name(&inner.elem),
        syn::Type::Group(inner) => type_name(&inner.elem),
        _ => "_".to_owned(),
    }
}

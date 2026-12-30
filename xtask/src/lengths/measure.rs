//! Measures one Rust source: the lines of the file and of every function in it.

mod directory;
mod include;
mod kept;

use anyhow::{Context as _, Result};
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};

use self::directory::Directory;
use self::kept::Declared;
use super::{
    Kept, Length, Measured, Subject, TEST_MODULE, has_test_limits, is_example_file, is_test_file,
};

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
/// one likes; code that is in a file the measure does not open (`include!`, as far as
/// [`mod@include`] sees it called, imported under another name or written among the tokens
/// of another macro; a module kept by `#[path]` in a file that is no `.rs`, or outside
/// the directories that are measured, be it one of tests; a `#[path]` among the tokens
/// of a macro, where it is not read; the step refuses as well a file that is not where
/// its `#[path]` is read, [`Kept`]); and, outside the test directory of a crate, what
/// would take the limit of tests without being tests: a module named `tests` that is
/// not `#[cfg(test)]`, another module kept in a file `tests.rs`, code kept by `#[path]`
/// among the tests or the examples (see [`kept::problems_of`]), and a function, a type
/// or a trait named `tests`. A `#[path]` is read inside `#[cfg_attr(…)]` as well, from
/// the directory the compiler reads it from ([`Directory`]), and a module is
/// `#[cfg(test)]` only if its condition cannot hold without `test`
/// ([`holds_only_in_tests`]).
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
        directories: Directory::of_file(file),
        around: Vec::new(),
        measured: Measured {
            lengths: vec![Length {
                subject: Subject::File(file.to_owned()),
                lines: source.lines().count(),
                at: 1,
            }],
            refused: Vec::new(),
            kept: Vec::new(),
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
    /// The directories the files of the modules declared here are read from: those of
    /// the file, and inside an inline module those below them.
    directories: Vec<Directory>,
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

    /// Where and how `module` is declared, its files read from `directories`.
    fn declared<'d>(&self, module: &syn::ItemMod, directories: &'d [Directory]) -> Declared<'d> {
        Declared {
            directories,
            of_tests: is_for_tests(&module.attrs),
            is_code: !(self.in_tests || self.is_example),
            test_names_are_free: self.test_names_are_free,
        }
    }

    /// Refuses a directory that a `#[path]` names for what is inside the inline module
    /// `module`, read from `inside`, where no module may be kept
    /// ([`kept::problem_of_directories`]).
    fn refuse_directories(&mut self, module: &syn::ItemMod, inside: &[Directory]) {
        let name = &module.ident;
        if let Some(problem) = kept::problem_of_directories(&self.declared(module, inside)) {
            let line = name.span().start().line;
            (self.measured.refused)
                .push(format!("{}:{line}: the module {name} {problem}", self.file));
        }
    }

    /// Refuses each file that the module `module`, declared without a body, is kept in
    /// where a module may not be ([`kept::problems_of`]), and notes the others, which
    /// have to be where they are read ([`Kept`]).
    fn refuse_kept(&mut self, module: &syn::ItemMod) {
        let name = &module.ident;
        let declared = self.declared(module, &self.directories);
        let kept = kept::kept_paths(&module.attrs);
        let at = format!("{}:{}", self.file, name.span().start().line);
        let problems = kept::problems_of(&name.unraw().to_string(), &kept, &declared);
        if problems.is_empty() {
            let read = kept::readings_of(&name.unraw().to_string(), &kept, &declared);
            self.measured.kept.extend(read.into_iter().map(|reading| {
                let missing = format!("{at}: the module {name} {}", reading.if_missing());
                Kept {
                    read_as: reading.files,
                    missing,
                }
            }));
        }
        for problem in problems {
            (self.measured.refused).push(format!("{at}: the module {name} {problem}"));
        }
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
        if include::is_called_by(&node.path) {
            self.refuse_include(node.path.span().start().line);
        }
        // What a macro is called or defined with is not parsed: an `include!` and a
        // `#[path]` written there are found among the tokens.
        for line in include::calls_among(node.tokens.clone()) {
            self.refuse_include(line);
        }
        for line in kept::paths_among(node.tokens.clone()) {
            self.measured.refused.push(format!(
                "{}:{line}: a #[path] inside a macro keeps a module in a file that is not \
                 looked for: there it is not read. Declare the module outside the macro",
                self.file
            ));
        }
        visit::visit_macro(self, node);
    }

    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        for line in include::aliases_in(node) {
            self.refuse_include(line);
        }
        visit::visit_item_use(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let of_tests = is_for_tests(&node.attrs);
        if !of_tests {
            self.keep_for_tests("module that is not #[cfg(test)]", &node.ident);
        }
        let name = node.ident.unraw().to_string();
        let around = if node.content.is_some() {
            // A `#[path]` on an inline module names the directory of the modules inside.
            let named = kept::kept_paths(&node.attrs);
            let inside = Directory::inside(&self.directories, &name, &named);
            self.refuse_directories(node, &inside);
            Some(std::mem::replace(&mut self.directories, inside))
        } else {
            self.refuse_kept(node);
            None
        };
        let in_tests = self.in_tests;
        self.in_tests = in_tests || of_tests;
        self.inside(name, |meter| visit::visit_item_mod(meter, node));
        self.in_tests = in_tests;
        if let Some(around) = around {
            self.directories = around;
        }
    }

    fn visit_block(&mut self, node: &'ast syn::Block) {
        let around = Directory::in_a_block(&self.directories)
            .map(|inside| std::mem::replace(&mut self.directories, inside));
        visit::visit_block(self, node);
        if let Some(around) = around {
            self.directories = around;
        }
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

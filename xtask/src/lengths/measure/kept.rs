//! Where a `#[path]` keeps a module: the file it names, read from the directory the
//! compiler reads it from, and whether a module may be kept there.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;

use super::super::{DIRECTORIES, TEST_MODULE, has_test_limits, is_example_file};
use super::{holds_only_in_tests, members_of};
use crate::files;

/// The attribute that keeps a module in a file of its own choosing.
const PATH: &str = "path";

/// The files whose modules are read from their own directory by their name alone: the
/// roots of a crate and the file of a directory's module.
const DIRECTORY_FILES: [&str; 3] = ["lib.rs", "main.rs", "mod.rs"];

/// The directories of a crate, beside its `src`, whose files are each the root of a
/// program of their own.
const ROOT_DIRECTORIES: [&str; 3] = ["tests", "examples", "benches"];

/// A file that a module is kept in by `#[path]`.
pub(super) struct KeptIn {
    path: String,
    /// Whether a `#[cfg_attr(test, …)]` chooses the file, so that it is read only where
    /// tests are compiled.
    for_tests: bool,
    /// Whether a `#[cfg_attr(…)]` chooses the file, so that a build it does not hold in
    /// reads the module where its name says.
    chosen: bool,
}

/// The files that the attributes of a module keep it in: the `#[path]` written on it,
/// and each one inside a `#[cfg_attr(…)]`, which chooses a file for some builds.
pub(super) fn kept_paths(attributes: &[syn::Attribute]) -> Vec<KeptIn> {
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
            }) if path.is_ident(PATH) => vec![KeptIn {
                path: text.value(),
                for_tests: false,
                chosen: false,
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
                        chosen: true,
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

/// A directory the compiler may read the files of modules from, at one place of a file.
///
/// A `#[path]` is read from the directory of the file it is written in; inside an
/// inline module, from a directory below that one, named after the inline modules
/// around it, and first after the file itself unless the file is the module of its
/// directory or a root ([`Directory::of_file`]): in `src/app.rs`, `mod inner { #[path =
/// "x.rs"] mod y; }` is `src/app/inner/x.rs`. A `#[path]` on an inline module names
/// that directory in place of all of this. There is more than one where a
/// `#[cfg_attr(…)]` chooses the directory of an inline module for some builds: a module
/// must be kept where it may be in each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Directory {
    /// Its parts from the workspace root; the first is empty for a path from the root
    /// of the file system.
    parts: Vec<String>,
    /// The name of the file's own module, which the first inline module puts before
    /// its own name.
    stem: Option<String>,
    /// Whether a `#[path]` on an inline module named it: a module inside is then in a
    /// file its own name does not place beside the file that declares it.
    moved: bool,
}

impl Directory {
    /// The directory the modules written at the top of `file` are read from.
    ///
    /// The file's own name comes before the name of an inline module unless the file is
    /// the module of its directory or a root of a crate: one of [`DIRECTORY_FILES`], a
    /// `build.rs`, or a file directly under the `tests`, the `examples`, the `benches`
    /// or the `src/bin` of a crate.
    ///
    /// Not seen: a file that is itself kept by a `#[path]`, or that a manifest names as a
    /// root, is read by the compiler as the module of its directory whatever its name.
    /// The measure reads a file alone and takes it by its name and its place, so a
    /// `#[path]` inside an inline module of such a file is read one directory too deep.
    /// No file is there then, and the step refuses that ([`Reading`]).
    pub(super) fn of_file(file: &str) -> Vec<Self> {
        let (directory, name) = file.rsplit_once('/').unwrap_or(("", file));
        let parts: Vec<String> = directory
            .split('/')
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        let beside_src = !parts.iter().any(|part| part == "src");
        let is_root = DIRECTORY_FILES.contains(&name)
            || parts.ends_with(&["src".to_owned(), "bin".to_owned()])
            || (beside_src && name == "build.rs")
            || (beside_src
                && (parts.last()).is_some_and(|last| ROOT_DIRECTORIES.contains(&last.as_str())));
        let stem = name
            .strip_suffix(".rs")
            .filter(|_| !is_root)
            .map(str::to_owned);
        vec![Self {
            parts,
            stem,
            moved: false,
        }]
    }

    /// The directories read from inside a block (the body of a function, the value of a
    /// constant) that is written where modules are read from `around`, if they are
    /// others: in a block the file's own name is not put before an inline module's.
    pub(super) fn in_a_block(around: &[Self]) -> Option<Vec<Self>> {
        around
            .iter()
            .any(|directory| directory.stem.is_some())
            .then(|| {
                let inside = around.iter().cloned().map(|directory| Self {
                    stem: None,
                    ..directory
                });
                inside.collect()
            })
    }

    /// The directories the modules inside the inline module `name` are read from, which
    /// is declared where they are read from `around` and has the `#[path]`s `kept`.
    pub(super) fn inside(around: &[Self], name: &str, kept: &[KeptIn]) -> Vec<Self> {
        let by_name = kept.iter().all(|kept| kept.chosen);
        let mut inside = Vec::new();
        for directory in around {
            if by_name {
                let mut parts = directory.parts.clone();
                parts.extend(directory.stem.clone());
                parts.push(name.to_owned());
                inside.push(Self {
                    parts,
                    stem: None,
                    moved: directory.moved,
                });
            }
            inside.extend(kept.iter().map(|kept| Self {
                parts: joined(&directory.parts, &kept.path),
                stem: None,
                moved: true,
            }));
        }
        inside.dedup();
        inside
    }
}

/// The parts of the path `path` read from the directory `from`, with every `.` and
/// every `name/..` taken out, as no directory of the sources is a link. A path from the
/// root of the file system begins with an empty part, and stays under that root.
fn joined(from: &[String], path: &str) -> Vec<String> {
    let mut parts = if path.starts_with(['/', '\\']) {
        vec![String::new()]
    } else {
        from.to_vec()
    };
    for part in path.split(['/', '\\']) {
        match (part, parts.last().map(String::as_str)) {
            ("" | ".", _) | ("..", Some("")) => {}
            ("..", Some(last)) if last != ".." => {
                parts.pop();
            }
            _ => parts.push(part.to_owned()),
        }
    }
    parts
}

/// Whether the file `target` is one the step measures: under one of [`DIRECTORIES`].
/// A path from the root of the file system is under none, whatever it goes on with.
fn is_measured(target: &str) -> bool {
    let top = target.split('/').next();
    DIRECTORIES.iter().any(|directory| top == Some(directory))
}

/// Where and how a module is declared, as far as it decides where it may be kept.
#[derive(Clone, Copy)]
pub(super) struct Declared<'a> {
    /// The directories its file is read from ([`Directory`]).
    pub(super) directories: &'a [Directory],
    /// Whether the module is `#[cfg(test)]` itself.
    pub(super) of_tests: bool,
    /// Whether what is around it is code: neither compiled for tests alone nor part of
    /// an example.
    pub(super) is_code: bool,
    /// Whether the file that declares it is in the test directory of a crate, where the
    /// name `tests` decides nothing.
    pub(super) test_names_are_free: bool,
}

/// What is wrong with each file that the module `name`, declared without a body, is kept
/// in ([`problem_of`]): the files its `#[path]`s `kept` name, or, with none, the one its
/// name gives it below a directory that the `#[path]` of an inline module named.
/// Elsewhere its name keeps it beside the file that declares it.
pub(super) fn problems_of(name: &str, kept: &[KeptIn], declared: &Declared<'_>) -> Vec<String> {
    if !kept.is_empty() {
        return kept
            .iter()
            .filter_map(|kept| problem_of(name, kept, declared))
            .collect();
    }
    let moved = moved_of(declared);
    if moved.is_empty() {
        return Vec::new();
    }
    let below = Declared {
        directories: &moved,
        ..*declared
    };
    (problem_of(name, &by_name(name), &below).into_iter()).collect()
}

/// The directories of `declared` that the `#[path]` of an inline module named.
fn moved_of(declared: &Declared<'_>) -> Vec<Directory> {
    (declared.directories.iter())
        .filter(|directory| directory.moved)
        .cloned()
        .collect()
}

/// The file the name of the module `name` gives it, in the directory it is read from.
fn by_name(name: &str) -> KeptIn {
    KeptIn {
        path: format!("{name}.rs"),
        for_tests: false,
        chosen: false,
    }
}

/// Where one file of a module is read, as [`problems_of`] judged it.
pub(super) struct Reading {
    /// The file as the source names it.
    written: String,
    /// The files, from the workspace root, one of which it is: one for a `#[path]`,
    /// and for a name the file of that name or the `mod.rs` of its directory.
    pub(super) files: Vec<String>,
}

impl Reading {
    /// What is wrong with the module if none of the files is there: the measure and
    /// the compiler then read it from different directories ([`Directory::of_file`]),
    /// and the file compiled is not the one that was judged.
    pub(super) fn if_missing(&self) -> String {
        format!(
            "is kept in {}, read as {}, where there is no file: the compiler reads it \
             from another directory than the measure does, as it does in a file that is \
             itself kept by a #[path] or named as a root by a manifest. Declare the \
             module outside an inline module, or keep its file where it is read",
            self.written,
            self.files.join(" or ")
        )
    }
}

/// Where each file of the module `name` is read: the files [`problems_of`] judges.
pub(super) fn readings_of(name: &str, kept: &[KeptIn], declared: &Declared<'_>) -> Vec<Reading> {
    let file_in = |directory: &Directory, path: &str| joined(&directory.parts, path).join("/");
    let mut readings = Vec::new();
    for kept in kept {
        readings.extend(declared.directories.iter().map(|directory| Reading {
            written: kept.path.clone(),
            files: vec![file_in(directory, &kept.path)],
        }));
    }
    if kept.is_empty() {
        let (file, of_directory) = (by_name(name).path, format!("{name}/mod.rs"));
        readings.extend(moved_of(declared).iter().map(|moved| Reading {
            files: vec![file_in(moved, &file), file_in(moved, &of_directory)],
            written: file.clone(),
        }));
    }
    readings.dedup_by(|one, other| one.files == other.files);
    readings
}

/// What is wrong with the file that `kept` keeps the module `name` in, if the measure
/// does not open it or would measure code in it as tests.
///
/// A file under a directory `tests` has the limits of tests, and an example of a crate
/// may keep its modules there, so code is kept neither under such a directory nor among
/// the examples: only what is compiled for tests alone is (a `#[cfg(test)]` module, what
/// is inside one, a file chosen by `#[cfg_attr(test, …)]`), and what the tests and the
/// examples of a crate keep themselves. Where the file is, is asked of the directories
/// it is read from, not of the path as it is written: `tests/../ledger.rs` is beside the
/// file that names it.
///
/// A file outside the directories that are measured is opened by nothing, so no module
/// is kept there, of code or of tests ([`is_measured`]).
fn problem_of(name: &str, kept: &KeptIn, declared: &Declared<'_>) -> Option<String> {
    let kept_in = &kept.path;
    let for_tests = kept.for_tests || declared.of_tests;
    let file_name = kept_in.rsplit(['/', '\\']).next().unwrap_or(kept_in);
    let mut targets: Vec<String> = declared
        .directories
        .iter()
        .map(|directory| joined(&directory.parts, kept_in).join("/"))
        .collect();
    targets.dedup();
    let is_code = declared.is_code && !for_tests;
    if !files::is_rust(file_name) {
        Some(format!(
            "is kept in {kept_in}, which is no .rs file and is not measured"
        ))
    } else if file_name == "tests.rs"
        && !(for_tests && name == TEST_MODULE)
        && !declared.test_names_are_free
    {
        Some(format!(
            "is kept in a file named tests.rs, which has the limits of tests: the name is \
             kept for the #[cfg(test)] module `{TEST_MODULE}`"
        ))
    } else if is_code && targets.iter().any(|target| has_test_limits(target)) {
        Some(format!(
            "is kept in {kept_in}, under a directory `{TEST_MODULE}`, whose files have the \
             limits of tests: only a #[cfg(test)] module is kept there"
        ))
    } else if is_code && targets.iter().any(|target| is_example_file(target)) {
        Some(format!(
            "is kept in {kept_in}, among the examples of a crate, which may keep their \
             modules among its tests: only an example or a #[cfg(test)] module is kept there"
        ))
    } else {
        let outside = targets.iter().find(|target| !is_measured(target))?;
        Some(format!(
            "is kept in {kept_in}, read as {outside}: outside the directories that are \
             measured ({}), so its file has no limit at all",
            DIRECTORIES.join(", ")
        ))
    }
}

/// The lines of each `#[path = …]` among `tokens`, which a macro was called or defined
/// with: written on a module there, or chosen by a `#[cfg_attr(…)]`. The tokens are not
/// parsed, so which module it is on and where that module is declared are not known,
/// and neither is the file where the path is a fragment of the macro (`#[path = $file]`).
pub(super) fn paths_among(tokens: TokenStream) -> Vec<usize> {
    fn is_mark(tree: Option<&TokenTree>, mark: char) -> bool {
        matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == mark)
    }
    /// The line of the `path =` that the attribute written as `attribute` holds.
    fn path_of(attribute: &[TokenTree]) -> Option<usize> {
        match attribute {
            [TokenTree::Ident(name), rest @ ..]
                if name.unraw() == PATH && is_mark(rest.first(), '=') =>
            {
                Some(name.span().start().line)
            }
            [TokenTree::Ident(name), TokenTree::Group(members), ..]
                if name.unraw() == "cfg_attr" =>
            {
                let members: Vec<TokenTree> = members.stream().into_iter().collect();
                members
                    .split(|tree| is_mark(Some(tree), ','))
                    .skip(1)
                    .find_map(path_of)
            }
            _ => None,
        }
    }
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut lines = Vec::new();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        // `#[…]`, and `#![…]` at the head of what is inside something.
        let before = &trees[..at];
        let is_attribute = group.delimiter() == Delimiter::Bracket
            && match before {
                [.., hash, bang] if is_mark(Some(bang), '!') => is_mark(Some(hash), '#'),
                [.., hash] => is_mark(Some(hash), '#'),
                [] => false,
            };
        let inside: Vec<TokenTree> = group.stream().into_iter().collect();
        if is_attribute {
            lines.extend(path_of(&inside));
        }
        lines.extend(paths_among(group.stream()));
    }
    lines
}

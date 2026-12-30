//! Where a `#[path]` keeps a module: the file it names, read from the directory the
//! compiler reads it from, and whether a module may be kept there.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt as _;

use super::super::{DIRECTORIES, TEST_MODULE, has_test_limits, is_example_file};
use super::directory::{Directory, joined};
use super::{holds_only_in_tests, members_of};
use crate::files;

/// The attribute that keeps a module in a file of its own choosing.
const PATH: &str = "path";

/// A file that a module is kept in by `#[path]`.
pub(super) struct KeptIn {
    pub(super) path: String,
    /// Whether a `#[cfg_attr(test, …)]` chooses the file, so that it is read only where
    /// tests are compiled.
    pub(super) for_tests: bool,
    /// Whether a `#[cfg_attr(…)]` chooses the file, so that a build it does not hold in
    /// reads the module where its name says.
    pub(super) chosen: bool,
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
/// in ([`problem_of`]): the files its `#[path]`s `kept` name, and the one its name gives
/// it below a directory that the `#[path]` of an inline module named, if some build
/// reads it by its name ([`is_read_by_name`]). Elsewhere its name keeps it beside the
/// file that declares it.
pub(super) fn problems_of(name: &str, kept: &[KeptIn], declared: &Declared<'_>) -> Vec<String> {
    let mut problems: Vec<String> = kept
        .iter()
        .filter_map(|kept| problem_of(name, kept, declared))
        .collect();
    let moved = moved_of(declared);
    if is_read_by_name(kept) && !moved.is_empty() {
        let below = Declared {
            directories: &moved,
            ..*declared
        };
        problems.extend(problem_of(name, &by_name(name), &below));
    }
    problems
}

/// Whether some build may read a module that has the `#[path]`s `kept` by its name:
/// it has none, or a `#[cfg_attr(…)]` chooses each, and a build may take none of them.
fn is_read_by_name(kept: &[KeptIn]) -> bool {
    kept.iter().all(|kept| kept.chosen)
}

/// A file standing in for whatever a directory holds, where the directory is judged.
const STAND_IN: &str = "_.rs";

/// What is wrong with a directory that a `#[path]` named for what is inside an inline
/// module, of the directories of `declared`, which are the ones inside that module
/// ([`Directory::inside`]): what [`problem_of`] asks of a kept file, asked of a file
/// standing in for whatever the directory holds.
///
/// The directory is judged where it is written, so the answer holds for everything
/// inside, the modules the measure does not see as well: one that a macro declares
/// there is in a file the step opens, with the limits of code.
pub(super) fn problem_of_directories(declared: &Declared<'_>) -> Option<String> {
    let is_code = declared.is_code && !declared.of_tests;
    moved_of(declared).iter().find_map(|moved| {
        let directory = match moved.parts.as_slice() {
            [] => "the root of the workspace".to_owned(),
            [root] if root.is_empty() => "/".to_owned(),
            parts => parts.join("/"),
        };
        let stand_in = [joined(&moved.parts, STAND_IN).join("/")];
        let inside = format!("keeps what is inside it in {directory}");
        let misplaced = if is_code && !moved.for_tests {
            Misplaced::code(&stand_in)
        } else {
            Misplaced::anything(&stand_in)
        };
        Some(match misplaced? {
            Misplaced::UnderTests => format!(
                "{inside}, under a directory `{TEST_MODULE}`, whose files have the limits \
                 of tests: only a #[cfg(test)] module keeps its modules there"
            ),
            Misplaced::AmongExamples => format!(
                "{inside}, among the examples of a crate, which may keep their modules \
                 among its tests: only an example or a #[cfg(test)] module keeps its \
                 modules there"
            ),
            Misplaced::NotMeasured(_) => format!(
                "{inside}: outside the directories that are measured ({}), so a file \
                 there has no limit at all",
                DIRECTORIES.join(", ")
            ),
        })
    })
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
    /// Whether only some builds read it here: a `#[cfg_attr(…)]` chooses another
    /// `#[path]` for the others, of the module or of an inline module around it.
    in_some_builds: bool,
}

impl Reading {
    /// What is wrong with the module if none of the files is there.
    ///
    /// Read here in every build, the file is missing because the measure and the
    /// compiler read it from different directories ([`Directory::of_file`]), and the
    /// file compiled is not the one that was judged. Read here in some builds only, it
    /// may be one that no build reads, where the conditions leave none that takes none
    /// of them (`unix` and `not(unix)`): the measure cannot tell, and says what to
    /// write so that it need not.
    pub(super) fn if_missing(&self) -> String {
        let (written, files) = (&self.written, self.files.join(" or "));
        let some_builds = if self.in_some_builds {
            "a build that takes none of the #[cfg_attr]s that choose a #[path] for it, or \
             for a module around it, reads it there. If one of them holds wherever the \
             others do not, write its #[path] without the condition. Otherwise "
        } else {
            ""
        };
        format!(
            "is kept in {written}, read as {files}, where there is no file: {some_builds}\
             the compiler reads it from another directory than the measure does, as it \
             does in a file that is itself kept by a #[path] or named as a root by a \
             manifest. Declare the module outside an inline module, or keep its file \
             where it is read"
        )
    }
}

/// Where each file of the module `name` is read: the files [`problems_of`] judges, each
/// in every directory the module may be read from.
pub(super) fn readings_of(name: &str, kept: &[KeptIn], declared: &Declared<'_>) -> Vec<Reading> {
    let file_in = |directory: &Directory, path: &str| joined(&directory.parts, path).join("/");
    let several = declared.directories.len() > 1;
    let mut readings = Vec::new();
    for kept in kept {
        readings.extend(declared.directories.iter().map(|directory| Reading {
            written: kept.path.clone(),
            files: vec![file_in(directory, &kept.path)],
            in_some_builds: several,
        }));
    }
    if is_read_by_name(kept) {
        let (file, of_directory) = (by_name(name).path, format!("{name}/mod.rs"));
        readings.extend(moved_of(declared).iter().map(|moved| Reading {
            files: vec![file_in(moved, &file), file_in(moved, &of_directory)],
            written: file.clone(),
            in_some_builds: several || !kept.is_empty(),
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
    } else {
        let misplaced = if is_code {
            Misplaced::code(&targets)
        } else {
            Misplaced::anything(&targets)
        };
        Some(match misplaced? {
            Misplaced::UnderTests => format!(
                "is kept in {kept_in}, under a directory `{TEST_MODULE}`, whose files have \
                 the limits of tests: only a #[cfg(test)] module is kept there"
            ),
            Misplaced::AmongExamples => format!(
                "is kept in {kept_in}, among the examples of a crate, which may keep their \
                 modules among its tests: only an example or a #[cfg(test)] module is kept \
                 there"
            ),
            Misplaced::NotMeasured(outside) => format!(
                "is kept in {kept_in}, read as {outside}: outside the directories that are \
                 measured ({}), so its file has no limit at all",
                DIRECTORIES.join(", ")
            ),
        })
    }
}

/// Why no module is kept in a file that is read as one of some places.
enum Misplaced<'a> {
    /// One of the places is under a directory `tests`, and the module is code.
    UnderTests,
    /// One of the places is among the examples of a crate, and the module is code.
    AmongExamples,
    /// This place is outside the directories that are measured.
    NotMeasured(&'a str),
}

impl Misplaced<'_> {
    /// Why no code is kept in a file read as `targets`.
    fn code(targets: &[String]) -> Option<Misplaced<'_>> {
        if targets.iter().any(|target| has_test_limits(target)) {
            Some(Misplaced::UnderTests)
        } else if targets.iter().any(|target| is_example_file(target)) {
            Some(Misplaced::AmongExamples)
        } else {
            Self::anything(targets)
        }
    }

    /// Why nothing is kept in a file read as `targets`, be it compiled for tests alone
    /// or part of an example.
    fn anything(targets: &[String]) -> Option<Misplaced<'_>> {
        let outside = targets.iter().find(|target| !is_measured(target))?;
        Some(Misplaced::NotMeasured(outside))
    }
}

/// The lines of each `#[path = …]` among `tokens`, which a macro was called or defined
/// with: written on a module there, or chosen by a `#[cfg_attr(…)]`. The tokens are not
/// parsed, so which module it is on and where that module is declared are not known,
/// and neither is the file where the path is a fragment of the macro (`#[path = $file]`).
///
/// Not seen, as only the expansion would show it: an attribute that the macro is given
/// whole (`#[$meta]`, called with `path = "big.rs"`) or by its name (`#[$name =
/// "big.rs"]`, called with `path`). Among the tokens of the call that is a `path =`
/// like the named argument of a `format!`.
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

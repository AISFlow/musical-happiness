//! The directory the compiler reads the file of a module from, at one place of a source.

use super::kept::KeptIn;

/// The files whose modules are read from their own directory by their name alone: the
/// roots of a crate and the file of a directory's module.
const DIRECTORY_FILES: [&str; 3] = ["lib.rs", "main.rs", "mod.rs"];

/// The directories of a crate, beside its `src`, whose files are each the root of a
/// program of their own.
const ROOT_DIRECTORIES: [&str; 3] = ["tests", "examples", "benches"];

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
    pub(super) parts: Vec<String>,
    /// The name of the file's own module, which the first inline module puts before
    /// its own name.
    stem: Option<String>,
    /// Whether a `#[path]` on an inline module named it: a module inside is then in a
    /// file its own name does not place beside the file that declares it.
    pub(super) moved: bool,
    /// Whether only a build of tests reads from it: a `#[cfg_attr(test, …)]` chose it,
    /// or the directory it is below.
    pub(super) for_tests: bool,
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
    /// No file is there then, and the step refuses that ([`super::kept::Reading`]).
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
            for_tests: false,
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
                    ..directory.clone()
                });
            }
            inside.extend(kept.iter().map(|kept| Self {
                parts: joined(&directory.parts, &kept.path),
                stem: None,
                moved: true,
                for_tests: directory.for_tests || kept.for_tests,
            }));
        }
        inside.dedup();
        inside
    }
}

/// The parts of the path `path` read from the directory `from`, with every `.` and
/// every `name/..` taken out, as no directory of the sources is a link. A path from the
/// root of the file system begins with an empty part, and stays under that root.
pub(super) fn joined(from: &[String], path: &str) -> Vec<String> {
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

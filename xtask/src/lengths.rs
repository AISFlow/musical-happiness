//! `cargo xtask check`, the step "lengths": how long a Rust file and a function may be.
//!
//! The numbers are the constants of this file, and every file and function is held to
//! them: there is no list of what may be longer. Code that would go over is split. A
//! file or a function, of tests as well, grows only while it is short: the step "lengths
//! ratchet" ([`ratchet`]), which reads git, as this step does not.

mod measure;
pub(crate) mod ratchet;

use std::path::Path;

use anyhow::{Context as _, Result, bail};

use crate::files;
use crate::steps;

/// The most lines a file may have.
pub(crate) const MAX_FILE_LINES: usize = 500;

/// The most lines a function may have, from the line of its `fn` to the line of its
/// closing brace, comments and empty lines included. (clippy's `too_many_lines`, which
/// the workspace has on as well, counts 100 lines of code alone; this is the stricter.)
pub(crate) const MAX_FUNCTION_LINES: usize = 100;

/// The most lines a file of tests may have (see [`has_test_limits`]): more than code may,
/// as a test file is a list of cases that are read one at a time. It is a number of its
/// own, so that either limit is lowered alone.
pub(crate) const MAX_TEST_FILE_LINES: usize = 1000;

/// The most lines a function of tests may have, twice what one of code may, as a test is
/// often one long scene: one in a file that has the limits of tests, or in a module named
/// `tests`. The step refuses a module of that name that is not `#[cfg(test)]`, and a
/// function, a type or a trait of that name, so that the name says it.
pub(crate) const MAX_TEST_FUNCTION_LINES: usize = 2 * MAX_FUNCTION_LINES;

/// The name of the module that holds tests.
pub(crate) const TEST_MODULE: &str = "tests";

/// The directory of a crate's examples, next to its `src`.
const EXAMPLES: &str = "examples";

/// The directories whose `.rs` files are measured.
pub(crate) const DIRECTORIES: &[&str] = &["crates", "xtask"];

/// What a length is the length of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Subject {
    /// A file, by its path from the workspace root.
    File(String),
    /// A function, by its file and its name.
    Function {
        /// Its file, by the path from the workspace root.
        file: String,
        /// Its name with the modules, the type or the trait and the functions around
        /// it: `tests::Server::start`, `<AppError as From<StoreError>>::from`. Two
        /// functions of a file may still have one name (two `impl` blocks of a type,
        /// two `cfg` variants); those are told apart by their lengths alone.
        name: String,
    },
}

/// Whether a file is one of tests: a file under the directory `tests` of a crate, next
/// to its `src`, or the file `tests.rs` of a test module.
pub(crate) fn is_test_file(file: &str) -> bool {
    is_beside_src(file, TEST_MODULE) || file.rsplit('/').next() == Some("tests.rs")
}

/// Whether a file is a program under the directory `examples` of a crate, next to its
/// `src`: one that no release holds. The server's are the fakes its end-to-end tests
/// run, and the fakes themselves are written in the test directory of the crate.
pub(crate) fn is_example_file(file: &str) -> bool {
    is_beside_src(file, EXAMPLES)
}

/// Whether `file` is under the directory `named` of a crate, next to its `src`.
fn is_beside_src(file: &str, named: &str) -> bool {
    file.split('/')
        .take_while(|part| *part != "src")
        .any(|part| part == named)
}

/// Whether a file has the limits of tests: a file of tests ([`is_test_file`]), or one that
/// a test module keeps under its directory inside `src`, `src/app/tests/scenes.rs`. The
/// file is read alone and says nothing of what is above it, but the module whose files
/// that directory holds is named `tests`, and the step refuses one of that name that is
/// not `#[cfg(test)]`, in the file that declares it. A `#[path]` keeps a module where it
/// likes, so the step refuses one that keeps code under a directory `tests`, this one or
/// a crate's, as well: only what is compiled for tests alone is kept there, or a module
/// of the tests and the examples of a crate. As an example may keep its modules there,
/// code is not kept by `#[path]` among the examples of a crate either.
fn has_test_limits(file: &str) -> bool {
    let (directories, _) = file.rsplit_once('/').unwrap_or_default();
    is_test_file(file) || directories.split('/').any(|part| part == TEST_MODULE)
}

impl Subject {
    /// The file the subject is, or is in.
    fn file(&self) -> &str {
        match self {
            Self::File(file) | Self::Function { file, .. } => file,
        }
    }

    /// The most lines it may have without being listed.
    fn limit(&self) -> usize {
        match self {
            Self::File(file) if has_test_limits(file) => MAX_TEST_FILE_LINES,
            Self::File(_) => MAX_FILE_LINES,
            Self::Function { file, name } if has_test_limits(file) || is_in_test_module(name) => {
                MAX_TEST_FUNCTION_LINES
            }
            Self::Function { .. } => MAX_FUNCTION_LINES,
        }
    }
}

/// Whether the name of a function has the test module among what is around it. What
/// is written inside `<…>` is the type and the trait of an `impl`, not around it.
fn is_in_test_module(name: &str) -> bool {
    let mut depth = 0_usize;
    let outside: String = name
        .chars()
        .filter(|character| {
            match character {
                '<' => depth += 1,
                '>' => depth = depth.saturating_sub(1),
                _ => return depth == 0,
            }
            false
        })
        .collect();
    outside.split("::").any(|part| part == TEST_MODULE)
}

impl std::fmt::Display for Subject {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(file) => write!(formatter, "{file}"),
            Self::Function { file, name } => write!(formatter, "{file}: fn {name}"),
        }
    }
}

/// A length that was measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Length {
    pub(crate) subject: Subject,
    pub(crate) lines: usize,
    /// The line the subject starts on, from 1.
    pub(crate) at: usize,
}

/// What the measuring of the sources gave.
#[derive(Debug, Default)]
pub(crate) struct Measured {
    pub(crate) lengths: Vec<Length>,
    /// What is refused whatever its length, because it would make the measure say
    /// less than there is: each a line for the reader.
    pub(crate) refused: Vec<String>,
    /// The files that modules are kept in by `#[path]`, where the measure reads them.
    pub(crate) kept: Vec<Kept>,
}

/// A file that a `#[path]` keeps a module in, where the measure reads it.
///
/// The measure reads one source alone, and takes the directory a `#[path]` is read from
/// by the name and the place of the file it is written in. The compiler knows more: a
/// file that is itself kept by a `#[path]`, or that a manifest names as a root, is the
/// module of its directory whatever its name. Where the two read differently the
/// measure would judge a file that is not the one compiled, so the file has to be where
/// the measure reads it. That is all that is asked: another file planted where the
/// measure reads would answer for the one compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kept {
    /// The files, from the workspace root, one of which is the module's.
    pub(crate) read_as: Vec<String>,
    /// What to say if none of them is there: a line for the reader.
    pub(crate) missing: String,
}

impl Kept {
    /// Whether one of the files is in the workspace `root`.
    fn is_there(&self, root: &Path) -> bool {
        self.read_as.iter().any(|file| root.join(file).is_file())
    }
}

/// The step: measures the files and says what is over its limit.
///
/// # Errors
///
/// Fails if a file cannot be read, if the sources hold something the step refuses
/// whatever its length, or if any file or function is over its limit.
pub(crate) fn run(root: &Path) -> Result<()> {
    let measured = measure_all(root)?;
    let mut problems = measured.refused;
    problems.extend(judge(&measured.lengths));
    if problems.is_empty() {
        steps::say(&format!(
            "    every file is within {MAX_FILE_LINES} lines and every function within \
             {MAX_FUNCTION_LINES} (tests: {MAX_TEST_FILE_LINES} and {MAX_TEST_FUNCTION_LINES})"
        ));
        return Ok(());
    }
    for problem in &problems {
        steps::say(&format!("    {problem}"));
    }
    steps::say("    over a limit: shorten the code or split it");
    bail!("{} files or functions are over their limit", problems.len())
}

/// The length of every `.rs` file under [`DIRECTORIES`] and of every function in them.
fn measure_all(root: &Path) -> Result<Measured> {
    let mut measured = Measured::default();
    for directory in DIRECTORIES {
        for file in files::rust_files(&root.join(directory))? {
            let source = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            let shown = files::shown_path(root, &file);
            let source = measure::measure_source(&shown, &source)
                .with_context(|| format!("reading {shown}"))?;
            measured.lengths.extend(source.lengths);
            measured.refused.extend(source.refused);
            let missing = (source.kept.into_iter()).filter(|kept| !kept.is_there(root));
            measured.refused.extend(missing.map(|kept| kept.missing));
        }
    }
    Ok(measured)
}

/// Says each file and function that is over its limit, with where it starts: the files
/// first, then the functions, each in the order of their paths.
fn judge(measured: &[Length]) -> Vec<String> {
    let mut over: Vec<&Length> = measured
        .iter()
        .filter(|length| length.lines > length.subject.limit())
        .collect();
    over.sort_by(|one, other| one.subject.cmp(&other.subject));
    over.into_iter()
        .map(|length| {
            format!(
                "{}:{}: {} has {} lines, the limit is {}",
                length.subject.file(),
                length.at,
                length.subject,
                length.lines,
                length.subject.limit(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;

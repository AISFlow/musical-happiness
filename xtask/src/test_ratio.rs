//! `cargo xtask check`, in the step "layers": how many lines of tests there are for a
//! line of production code.
//!
//! Tests are code to read and to keep: the guard counts both kinds in the crates and in
//! the web app and refuses more tests for the production code there is than
//! [`RUST_TEST_RATIO_MAX`] and [`WEB_TEST_RATIO_MAX`] let. A ceiling is only ever
//! lowered, in the change that brings the ratio down. Every line counts, comments and
//! empty ones as well, as in the step "lengths".
//!
//! * Rust, the `.rs` files git lists under `crates/`: tests are the files named so
//!   ([`is_test_name`]), what no release compiles (the modules that only a build for tests
//!   does, and the examples, which are the fakes the end-to-end tests run), and what stands
//!   under `#[cfg(test)]` or the feature `test-util` inside the others
//!   ([`production`](crate::production)).
//! * The web app, the `.ts`, `.svelte` and `.js` files git lists under `apps/web/`: tests
//!   are those of [`WEB_TESTS`] and those named `*.test.*`, `*.spec.*` or `*.stories.*`;
//!   production code is the rest of `src/` that no generator writes. Tools are neither.

use std::collections::HashMap;
use std::fmt;

use anyhow::{Context as _, Result};

use crate::files::is_rust;
use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::names;
use crate::production::Source;

pub(crate) const GUARD: Guard = Guard {
    name: "more test code than the ceiling lets",
    switch: Switch::On,
    fix: "drop the tests that say what another says already, or put their cases in one \
          table; the ceilings of xtask/src/test_ratio.rs are only lowered",
};

/// The most lines of tests for a line of production Rust. The aim is 0.75.
const RUST_TEST_RATIO_MAX: f64 = 0.9099;

/// The most lines of tests for a line of the web app's production code. The aim is 0.75.
const WEB_TEST_RATIO_MAX: f64 = 0.8391;

/// The Rust that is counted, from the workspace root.
const RUST: &str = "crates/";

/// The web app, from the workspace root, and the extensions of its code.
const WEB: &str = "apps/web/";
const WEB_CODE: [&str; 3] = [".ts", ".svelte", ".js"];

/// The directories of the web app that hold tests alone.
const WEB_TESTS: [&str; 3] = ["tests/", "e2e/", "e2e-live/"];

/// The lines of code of one language.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Lines {
    production: u32,
    tests: u32,
}

impl Lines {
    fn add(&mut self, total: usize, tests: usize) -> Result<()> {
        self.tests += u32::try_from(tests)?;
        self.production += u32::try_from(total.saturating_sub(tests))?;
        Ok(())
    }

    fn ratio(self) -> f64 {
        f64::from(self.tests) / f64::from(self.production)
    }

    /// The place that is refused, where the ratio is over `ceiling` or there is no
    /// production code to have one: then the counting is broken.
    fn over(self, root: &str, ceiling: f64) -> Option<Place> {
        (self.production == 0 || self.ratio() > ceiling)
            .then(|| Place::new(root, 0, format!("{self}, over the ceiling {ceiling}")))
    }
}

impl fmt::Display for Lines {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { production, tests } = self;
        let ratio = self.ratio();
        write!(
            formatter,
            "prod {production}, test {tests}, test/prod {ratio:.4}"
        )
    }
}

/// The guard's places in the workspace: a language over its ceiling.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let (rust, web) = (rust_lines(workspace)?, web_lines(workspace)?);
    let read = format!(
        "Rust ({rust}, at most {RUST_TEST_RATIO_MAX}) and web ({web}, at most \
         {WEB_TEST_RATIO_MAX})"
    );
    let over = [
        rust.over(RUST, RUST_TEST_RATIO_MAX),
        web.over(WEB, WEB_TEST_RATIO_MAX),
    ];
    Ok((read, over.into_iter().flatten().collect()))
}

/// The lines of the crates' code.
fn rust_lines(workspace: &Workspace) -> Result<Lines> {
    let released: HashMap<&str, &Source> = workspace
        .rust()?
        .iter()
        .map(|source| (source.file.as_str(), source))
        .collect();
    let mut lines = Lines::default();
    for file in names::tracked_files(workspace.root())? {
        if !file.starts_with(RUST) || !is_rust(&file) {
            continue;
        }
        let total = lines_of(workspace, &file)?;
        let tests = match released.get(file.as_str()) {
            _ if is_test_name(&file) => total,
            Some(source) => source.test_lines.iter().cloned().map(Iterator::count).sum(),
            None => total,
        };
        lines.add(total, tests)?;
    }
    Ok(lines)
}

/// The lines of a file git lists; none of one that was deleted.
fn lines_of(workspace: &Workspace, file: &str) -> Result<usize> {
    let text = names::tracked_text(&workspace.root().join(file))
        .with_context(|| format!("reading {file}"))?;
    Ok(text.lines().count())
}

/// Whether a Rust file is one of tests by its path: in a directory `tests`, or named
/// `tests.rs`, `*_tests.rs` or `*_test.rs`.
fn is_test_name(file: &str) -> bool {
    let (directory, name) = file.rsplit_once('/').unwrap_or(("", file));
    directory.split('/').any(|part| part == "tests")
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_test.rs")
}

/// The lines of the web app's code.
fn web_lines(workspace: &Workspace) -> Result<Lines> {
    let mut lines = Lines::default();
    for source in workspace.web()? {
        if !is_web_test(&source.file) {
            lines.add(source.text.lines().count(), 0)?;
        }
    }
    for file in names::tracked_files(workspace.root())? {
        if is_web_test(&file) {
            let total = lines_of(workspace, &file)?;
            lines.add(total, total)?;
        }
    }
    Ok(lines)
}

/// Whether a file, from the workspace root, is one of the web app's tests.
fn is_web_test(file: &str) -> bool {
    let Some(inside) = file.strip_prefix(WEB) else {
        return false;
    };
    let name = inside.rsplit('/').next().unwrap_or(inside);
    WEB_CODE.iter().any(|extension| name.ends_with(extension))
        && (WEB_TESTS.iter().any(|tests| inside.starts_with(tests))
            || [".test.", ".spec.", ".stories."]
                .iter()
                .any(|kind| name.contains(kind)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{
        self,
        testing::{scratch, write},
    };

    #[test]
    fn a_test_is_told_by_its_path() {
        let rust = [
            ("crates/a/tests/api/main.rs", true),
            ("crates/a/src/b/tests/wide.rs", true),
            ("crates/a/src/b/tests.rs", true),
            ("crates/a/src/b_tests.rs", true),
            ("crates/a/src/b_test.rs", true),
            ("crates/a/src/contests.rs", false),
        ];
        for (file, expected) in rust {
            assert_eq!(is_test_name(file), expected, "{file}");
        }
        let web = [
            ("apps/web/tests/ui/a.svelte", true),
            ("apps/web/e2e-live/a.support.ts", true),
            ("apps/web/src/lib/a.test.ts", true),
            ("apps/web/stories/A.stories.svelte", true),
            ("apps/web/stories/ASample.svelte", false),
            ("apps/web/tests/data/a.json", false),
            ("tools/zotero-plugin/tests/a.test.js", false),
        ];
        for (file, expected) in web {
            assert_eq!(is_web_test(file), expected, "{file}");
        }
    }

    /// A workspace of one line of production Rust and eight of tests, one of the web
    /// app's code and two of tests, a file git ignores and two that are gone.
    #[test]
    fn a_language_over_its_ceiling_is_a_place() {
        let root = scratch("test-ratio");
        for (_, directory) in crate::layers::CRATES {
            write(&root, &format!("{directory}/lib.rs"), "");
        }
        let (_, first) = crate::layers::CRATES[0];
        let lib =
            "fn a() {}\n#[cfg(test)]\nmod heap;\n#[cfg(test)]\nmod tests {\n    fn b() {}\n}\n";
        for (file, text) in [
            (format!("{first}/lib.rs").as_str(), lib),
            (&format!("{first}/heap.rs"), "fn c() {}\n"),
            ("crates/a/examples/e.rs", "fn main() {}\n"),
            ("crates/a/tests/gone.rs", "fn d() {}\n"),
            ("apps/web/package.json", "{\"scripts\":{}}"),
            ("apps/web/src/a.ts", "a;\n"),
            ("apps/web/src/gone.ts", "a;\n"),
            ("apps/web/tests/a.test.ts", "a;\nb;\n"),
            (".gitignore", "scratch.rs\n"),
        ] {
            write(&root, file, text);
        }
        files::git(&root, &["init", "--quiet"]).expect("git makes the repository");
        files::git(&root, &["add", "--all"]).expect("git lists the files");
        for gone in ["crates/a/tests/gone.rs", "apps/web/src/gone.ts"] {
            std::fs::remove_file(root.join(gone)).expect("the file goes");
        }
        write(&root, "crates/a/tests/scratch.rs", "fn e() {}\n");
        let (_, over) = places(&Workspace::new(&root)).expect("the sources read");
        let over: Vec<String> = over.iter().map(Place::to_string).collect();
        assert_eq!(over.len(), 2, "{over:?}");
        assert!(over[0].contains("prod 1, test 8,"), "{over:?}");
        assert!(over[1].contains("prod 1, test 2,"), "{over:?}");
        let nothing = Lines::default();
        assert!(nothing.over(RUST, RUST_TEST_RATIO_MAX).is_some());
    }
}

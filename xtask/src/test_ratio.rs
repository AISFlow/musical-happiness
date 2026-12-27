//! `cargo xtask check`, in the step "layers": how many lines of tests there are for a
//! line of production code.
//!
//! Tests are code to read and to keep: the guard counts both kinds in the crates and in
//! the web app and refuses more tests for the production code there is than
//! [`RUST_TEST_RATIO_MAX`] and [`WEB_TEST_RATIO_MAX`] let. A ceiling is only ever
//! lowered, in the change that brings the ratio down. Every line counts, comments and
//! empty ones as well, as in the step "lengths".
//!
//! * Rust, the `.rs` files under `crates/`: tests are the files named so
//!   ([`is_test_name`]), the modules that only a build for tests compiles, and what stands
//!   under `#[cfg(test)]` or the feature `test-util` inside the others
//!   ([`production`](crate::production)).
//! * The web app, the `.ts`, `.svelte` and `.js` files git lists under `apps/web/`: tests
//!   are those of [`WEB_TESTS`] and those named `*.test.*`, `*.spec.*` or `*.stories.*`;
//!   production code is the rest of `src/` that no generator writes. Tools are neither.

use std::collections::HashMap;
use std::fmt;

use anyhow::{Context as _, Result};

use crate::files;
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
const RUST_TEST_RATIO_MAX: f64 = 1.05;

/// The most lines of tests for a line of the web app's production code. The aim is 0.75.
const WEB_TEST_RATIO_MAX: f64 = 0.88;

/// The Rust that is counted, from the workspace root.
const RUST: &str = "crates";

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

    /// The place that is refused, where the ratio is over `ceiling`.
    fn over(self, root: &str, ceiling: f64) -> Option<Place> {
        (self.ratio() > ceiling)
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

/// The lines of every `.rs` file of the crates.
fn rust_lines(workspace: &Workspace) -> Result<Lines> {
    let released: HashMap<&str, &Source> = workspace
        .rust()?
        .iter()
        .map(|source| (source.file.as_str(), source))
        .collect();
    let mut lines = Lines::default();
    for path in files::rust_files(&workspace.root().join(RUST))? {
        let file = files::shown_path(workspace.root(), &path);
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {file}"))?;
        let total = text.lines().count();
        let tests = match released.get(file.as_str()) {
            _ if is_test_name(&file) => total,
            Some(source) => source.test_lines.iter().cloned().map(Iterator::count).sum(),
            // A module of a crate that a release does not compile, against an example or
            // a build script, which are no module of one.
            None if file.contains("/src/") => total,
            None => 0,
        };
        lines.add(total, tests)?;
    }
    Ok(lines)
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
            let text = names::tracked_text(&workspace.root().join(&file))
                .with_context(|| format!("reading {file}"))?;
            let total = text.lines().count();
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
    use crate::files::testing::{scratch, write};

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

    #[test]
    fn inline_tests_and_modules_for_tests_are_not_production() {
        let root = scratch("test-ratio");
        for (_, directory) in crate::layers::CRATES {
            write(&root, &format!("{directory}/lib.rs"), "");
        }
        let (_, first) = crate::layers::CRATES[0];
        let lib =
            "fn a() {}\n#[cfg(test)]\nmod heap;\n#[cfg(test)]\nmod tests {\n    fn b() {}\n}\n";
        write(&root, &format!("{first}/lib.rs"), lib);
        write(&root, &format!("{first}/heap.rs"), "fn c() {}\n");
        write(&root, "crates/a/examples/e.rs", "fn main() {}\n");
        let lines = rust_lines(&Workspace::new(&root)).expect("the sources read");
        let expected = Lines {
            production: 2,
            tests: 7,
        };
        assert_eq!(lines, expected);
        assert!(lines.over(RUST, 3.5).is_none() && lines.over(RUST, 3.4).is_some());
    }
}

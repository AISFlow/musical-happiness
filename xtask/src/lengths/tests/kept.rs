//! Where a `#[path]` may keep a module: code is not kept among tests or examples.

use super::super::is_example_file;
use super::{CODE, refused};

/// A file of a test module inside `src`, which is compiled for tests alone.
const OF_TESTS: &str = "crates/a/src/app/tests.rs";

/// What a refusal says of a file under a directory `tests`, and of one among the
/// examples of a crate.
const UNDER_TESTS: &str = "under a directory `tests`";
const AMONG_EXAMPLES: &str = "among the examples of a crate";

/// What a refusal says of a file outside the directories the step measures.
const NOT_MEASURED: &str = "outside the directories that are measured";

/// Holds that `source`, read as the file `file`, has one module refused, for `why`.
#[track_caller]
fn assert_refused(file: &str, source: &str, why: &str) {
    let problems = refused(file, source);
    assert_eq!(problems.len(), 1, "{source}: {problems:?}");
    assert!(
        problems[0].starts_with(&format!("{file}:")) && problems[0].contains(why),
        "{source}: {problems:?}"
    );
}

/// Holds that nothing in `source`, read as the file `file`, is refused.
#[track_caller]
fn assert_kept(file: &str, source: &str, what: &str) {
    assert_eq!(refused(file, source), Vec::<String>::new(), "{what}");
}

#[test]
fn code_kept_by_a_path_under_a_directory_of_tests_is_refused() {
    for path in [
        "tests/foo.rs",
        "sub/tests/bar.rs",
        "../tests/baz.rs",
        r"sub\tests\bar.rs",
    ] {
        let source = format!("#[path = {path:?}]\nmod ledger;");
        assert_refused(CODE, &source, UNDER_TESTS);
        assert!(
            refused(CODE, &source)[0]
                .starts_with("crates/a/src/lib.rs:2: the module ledger is kept in"),
            "{path}"
        );
    }
    for (file, source, what) in [
        (
            CODE,
            "#[cfg(test)]\n#[path = \"tests/foo.rs\"]\nmod tests;",
            "the test module",
        ),
        (
            CODE,
            "#[cfg(all(test, unix))]\n#[path = \"sub/tests/bar.rs\"]\nmod scenes;",
            "a module of tests under another name",
        ),
        (
            CODE,
            "#[path = \"contests/foo.rs\"]\nmod one;\n#[path = \"tests_of/foo.rs\"]\nmod other;",
            "a directory of another name",
        ),
        (
            "crates/a/tests/api/main.rs",
            "#[path = \"../tests/common.rs\"]\nmod common;",
            "the tests of a crate",
        ),
        (
            "crates/a/examples/fake.rs",
            "#[path = \"../tests/api/fake.rs\"]\nmod fake;",
            "an example of a crate, which no release holds",
        ),
    ] {
        assert_kept(file, source, what);
    }
    assert!(
        !is_example_file("crates/a/src/examples/fake.rs") && !is_example_file(CODE),
        "a directory `examples` inside src is code"
    );
}

#[test]
fn a_kept_file_is_judged_by_where_it_is_not_by_how_its_path_is_written() {
    for path in [
        "./tests/foo.rs",
        "sub/../tests/bar.rs",
        "tests/sub/../bar.rs",
        "../src/tests/baz.rs",
        "../../b/tests/it.rs",
        "../../../../tests/outside.rs",
        "/srv/tests/absolute.rs",
        r"sub\..\tests\bar.rs",
    ] {
        assert_refused(
            CODE,
            &format!("#[path = {path:?}]\nmod ledger;"),
            UNDER_TESTS,
        );
    }
    for path in [
        "tests/../ledger.rs",
        "tests/sub/../../ledger.rs",
        "./ledger.rs",
        "../tests/../src/ledger.rs",
        r"tests\..\ledger.rs",
    ] {
        assert_kept(
            CODE,
            &format!("#[path = {path:?}]\nmod ledger;"),
            "a file beside the one that names it, whatever the way there",
        );
    }
    assert_refused(
        "crates/a/src/app/billing.rs",
        "#[path = \"../../tests/common.rs\"]\nmod common;",
        UNDER_TESTS,
    );
}

#[test]
fn a_path_chosen_by_cfg_attr_is_read_as_one_written_on_the_module() {
    for source in [
        "#[cfg_attr(unix, path = \"../tests/platform.rs\")]\nmod platform;",
        "#[cfg_attr(unix, allow(unused), path = \"tests/platform.rs\",)]\nmod platform;",
        "#[cfg_attr(unix, cfg_attr(feature = \"fast\", path = \"tests/platform.rs\"))]\nmod platform;",
        "#[cfg_attr(not(test), path = \"tests/real.rs\")]\nmod clock;",
        "#[cfg_attr(any(test, unix), path = \"tests/real.rs\")]\nmod clock;",
        "#[cfg_attr(true, path = \"tests/big.rs\")]\nmod big;",
        "#[cfg_attr(all(), path = \"tests/big.rs\")]\nmod big;",
        "#[cfg_attr(version(\"1.90\"), path = \"tests/big.rs\")]\nmod big;",
        "#[cfg_attr(unix, doc = include_str!(\"big.md\"), path = \"tests/big.rs\")]\nmod big;",
        "#[cfg_attr(unix, unsafe(no_mangle), path = \"tests/big.rs\")]\nmod big;",
        "#[cfg_attr(unix, path = \"unix.rs\")]\n#[cfg_attr(windows, path = \"tests/windows.rs\")]\nmod platform;",
    ] {
        assert_refused(CODE, source, UNDER_TESTS);
    }
    for (source, what) in [
        (
            "#[cfg_attr(test, path = \"tests/helper.rs\")]\nmod clock;",
            "a file chosen for tests alone",
        ),
        (
            "#[cfg_attr(unix, cfg_attr(test, path = \"tests/helper.rs\"))]\nmod clock;",
            "a file chosen for the tests of one platform",
        ),
        (
            "#[cfg(test)]\n#[cfg_attr(unix, path = \"tests/unix.rs\")]\nmod scenes;",
            "a file chosen for a module of tests",
        ),
        (
            "#[cfg_attr(unix, path = \"unix.rs\")]\nmod platform;",
            "a file that is under no directory of tests",
        ),
    ] {
        assert_kept(CODE, source, what);
    }
    // The two refusals that were there before read the same paths.
    let problems = refused(
        CODE,
        "#[cfg_attr(unix, path = \"big.inc\")]\nmod big;\n\
         #[cfg_attr(unix, path = \"billing/tests.rs\")]\nmod ledger;",
    );
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(
        problems[0].starts_with("crates/a/src/lib.rs:2: the module big is kept in big.inc")
            && problems[1].starts_with(
                "crates/a/src/lib.rs:4: the module ledger is kept in a file named tests.rs"
            ),
        "{problems:?}"
    );
}

#[test]
fn only_a_condition_that_cannot_hold_without_test_makes_a_module_of_tests() {
    let kept_by = |condition: &str| {
        refused(
            CODE,
            &format!("#[cfg({condition})]\n#[path = \"../tests/platform.rs\"]\nmod platform;"),
        )
    };
    for condition in [
        "any(test, unix)",
        "any(test, feature = \"test-util\")",
        "any(test, all(test, unix))",
        "any(test)",
        "unix",
        "not(test)",
        "not(not(test))",
        "all(unix, not(test))",
        "all(unix, any(test, windows))",
    ] {
        assert_eq!(kept_by(condition).len(), 1, "{condition}");
    }
    for condition in ["test", "all(test, unix)", "all(unix, all(windows, test))"] {
        assert_eq!(kept_by(condition), Vec::<String>::new(), "{condition}");
    }
    assert_kept(
        CODE,
        "#[cfg(unix)]\n#[cfg(test)]\n#[path = \"tests/unix.rs\"]\nmod scenes;",
        "two conditions on one module hold together",
    );
}

#[test]
fn what_is_compiled_for_tests_alone_keeps_its_modules_among_tests() {
    for (file, source, what) in [
        (
            CODE,
            "#[cfg(test)]\nmod fixtures {\n    #[path = \"tests/helpers.rs\"]\n    mod helpers;\n}",
            "a module inside a module of tests",
        ),
        (
            CODE,
            "#[cfg(test)]\nmod fixtures {\n    mod deeper {\n        #[path = \"tests/helpers.rs\"]\n        mod helpers;\n    }\n}",
            "and one deeper inside it",
        ),
        (
            OF_TESTS,
            "#[path = \"tests/helpers.rs\"]\nmod helpers;",
            "a module of the file of a test module",
        ),
        (
            OF_TESTS,
            "#[cfg(not(test))]\n#[path = \"tests/never.rs\"]\nmod never;",
            "even one that such a file never compiles",
        ),
        (
            "crates/a/src/app/tests/scenes.rs",
            "#[path = \"../tests/common.rs\"]\nmod common;",
            "a module of a file under the directory of a test module",
        ),
    ] {
        assert_kept(file, source, what);
    }
    assert_refused(
        CODE,
        "mod fixtures {\n    #[path = \"tests/helpers.rs\"]\n    mod helpers;\n}",
        UNDER_TESTS,
    );
    let problems = refused(
        CODE,
        "#[cfg(test)]\nmod fixtures {\n    mod inner {}\n}\n#[path = \"tests/helpers.rs\"]\nmod helpers;",
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("crates/a/src/lib.rs:6: the module helpers is kept in"),
        "what comes after a module of tests is code again: {problems:?}"
    );
}

#[test]
fn code_is_not_kept_among_the_examples_which_keep_theirs_among_the_tests() {
    // The example may keep its code with the tests; were code kept in the example,
    // the tests' limits would reach a release through it.
    assert_kept(
        "crates/a/examples/demo/shared.rs",
        "#[path = \"../../tests/implementation.rs\"]\nmod implementation;",
        "an example keeps a module among the tests",
    );
    for source in [
        "#[path = \"../examples/demo/shared.rs\"]\nmod shared;",
        "#[path = \"../examples/fake.rs\"]\nmod fake;",
        "#[path = \"sub/../../examples/fake.rs\"]\nmod fake;",
        "#[cfg_attr(unix, path = \"../examples/demo/shared.rs\")]\nmod shared;",
        "#[cfg(any(test, unix))]\n#[path = \"../examples/demo/shared.rs\"]\nmod shared;",
    ] {
        assert_refused(CODE, source, AMONG_EXAMPLES);
    }
    for (file, source, what) in [
        (
            CODE,
            "#[cfg(test)]\n#[path = \"../examples/demo/shared.rs\"]\nmod shared;",
            "a module of tests",
        ),
        (
            "crates/a/tests/api/main.rs",
            "#[path = \"../../examples/demo/shared.rs\"]\nmod shared;",
            "the tests of a crate",
        ),
        (
            "crates/a/examples/fake.rs",
            "#[path = \"../examples/demo/shared.rs\"]\nmod shared;",
            "another example",
        ),
        (
            CODE,
            "#[path = \"examples/demo.rs\"]\nmod demo;",
            "a directory `examples` inside src, which is code",
        ),
        (
            CODE,
            "#[path = \"../examples/../src/demo.rs\"]\nmod demo;",
            "a way through the examples to a file of the code",
        ),
    ] {
        assert_kept(file, source, what);
    }
}

#[test]
fn a_module_is_not_kept_outside_the_directories_that_are_measured() {
    for path in [
        "../../../vendor/ledger.rs",
        "../../../../ledger.rs",
        "/srv/ledger.rs",
        "/crates/a/src/ledger.rs",
        "../../../cratesx/ledger.rs",
        r"..\..\..\apps\web\ledger.rs",
    ] {
        assert_refused(
            CODE,
            &format!("#[path = {path:?}]\nmod ledger;"),
            NOT_MEASURED,
        );
    }
    // A file that is not measured has no limit at all, of code or of tests.
    for (file, source) in [
        (
            CODE,
            "#[cfg(test)]\n#[path = \"../../../vendor/scenes.rs\"]\nmod scenes;",
        ),
        (
            CODE,
            "#[cfg_attr(unix, path = \"../../../vendor/unix.rs\")]\nmod platform;",
        ),
        (
            "crates/a/tests/api/main.rs",
            "#[path = \"../../../../shared/common.rs\"]\nmod common;",
        ),
        (
            "crates/a/examples/fake.rs",
            "#[path = \"../../../shared/fake.rs\"]\nmod fake;",
        ),
        (
            "xtask/src/main.rs",
            "#[path = \"../../scripts/steps.rs\"]\nmod steps;",
        ),
    ] {
        assert_refused(file, source, NOT_MEASURED);
    }
    for (file, path) in [
        (CODE, "../../b/src/ledger.rs"),
        (CODE, "../../../xtask/src/shared.rs"),
        (CODE, "../../../crates/a/src/ledger.rs"),
        ("xtask/src/main.rs", "../../crates/a/src/shared.rs"),
    ] {
        assert_kept(
            file,
            &format!("#[path = {path:?}]\nmod ledger;"),
            "a file of a directory that is measured, in whichever crate",
        );
    }
}

#[test]
fn a_path_among_the_tokens_of_a_macro_is_refused_wherever_it_points() {
    for source in [
        "macro_rules! keep { () => { #[path = \"../../outside.rs\"] mod hidden; }; }",
        "macro_rules! keep { () => { #[path = \"ledger.rs\"] mod ledger; }; }",
        "macro_rules! keep { ($file:literal) => { #[path = $file] mod hidden; }; }",
        "macro_rules! keep { () => { #[cfg_attr(unix, path = \"unix.rs\")] mod platform; }; }",
        "macro_rules! keep { () => { #[cfg_attr(unix, allow(unused), cfg_attr(test, path = \"scenes.rs\"))] mod scenes; }; }",
        "macro_rules! keep { () => { mod outer { #![path = \"named\"] mod inner; } }; }",
        "macro_rules! keep { () => { mod outer { mod inner { #[r#path = \"ledger.rs\"] mod ledger; } } }; }",
        "keep!(#[path = \"ledger.rs\"] mod ledger;);",
        "fn body() { keep! { #[path = \"ledger.rs\"] mod ledger; } }",
    ] {
        let problems = refused(CODE, source);
        assert_eq!(problems.len(), 1, "{source}: {problems:?}");
        assert!(
            problems[0].starts_with("crates/a/src/lib.rs:1: a #[path] inside a macro"),
            "{source}: {problems:?}"
        );
    }
    let problems = refused(
        CODE,
        "macro_rules! keep {\n    () => {\n        #[path = \"../../outside.rs\"]\n        \
         mod hidden;\n    };\n}\nkeep!();",
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("crates/a/src/lib.rs:3: a #[path] inside a macro"),
        "the line is the attribute's, not the macro's: {problems:?}"
    );
    for (source, what) in [
        (
            "macro_rules! route { () => { #[utoipa::path(get, path = \"/api/v1/things\")] fn things() {} }; }",
            "an attribute of another name that has a `path` of its own",
        ),
        (
            "macro_rules! made { () => { #[doc = \"path = x\"] #[serde(rename = \"path\")] struct Made; }; }",
            "the word in a text",
        ),
        (
            "macro_rules! pass { ($(#[$meta:meta])* $name:ident) => { $(#[$meta])* mod $name {} }; }",
            "attributes passed on as they were given",
        ),
        (
            "fn body(path: &str) -> bool { matches!([path == \"x\"], [true]) && vec![path = \"y\"].is_empty() }",
            "a value of the name in brackets",
        ),
    ] {
        assert_kept(CODE, source, what);
    }
}

//! A directory that a `#[path]` names for what is inside an inline module: judged where
//! it is written, whatever the measure sees inside, and a module there whose every
//! `#[path]` is conditional judged by its name as well.

use super::{CODE, refused};

/// Holds that `source`, as the file [`CODE`], is refused for exactly `expected`: each
/// the line of a module and how its refusal goes on after "the module ".
#[track_caller]
fn assert_refused_for(source: &str, expected: &[(usize, &str)]) {
    let problems = refused(CODE, source);
    let begins: Vec<String> = expected
        .iter()
        .map(|(line, refusal)| format!("{CODE}:{line}: the module {refusal}"))
        .collect();
    assert_eq!(problems.len(), begins.len(), "{source}: {problems:?}");
    for (problem, begin) in problems.iter().zip(&begins) {
        assert!(problem.starts_with(begin), "{source}: {problems:?}");
    }
}

/// A macro that declares a module by its name: the measure does not expand it, so it
/// does not see the module.
const DECLARE: &str = "macro_rules! declare { ($name:ident) => { mod $name; }; }\n";

#[test]
fn a_directory_that_a_path_names_is_judged_where_it_is_written() {
    const OUTSIDE: &str = "outer keeps what is inside it in vendor: outside the directories";
    let declared_in =
        |path: &str| format!("{DECLARE}#[path = {path:?}]\nmod outer {{\n    declare!(big);\n}}");
    // Whatever is inside: nothing the measure sees, or a module that a macro declares.
    assert_refused_for(
        "#[path = \"../../../vendor\"]\nmod outer {\n    fn kept_here() {}\n}",
        &[(2, OUTSIDE)],
    );
    assert_refused_for(&declared_in("../../../vendor"), &[(3, OUTSIDE)]);
    assert_refused_for(
        &declared_in("tests"),
        &[(
            3,
            "outer keeps what is inside it in crates/a/src/tests, under a directory `tests`",
        )],
    );
    assert_refused_for(
        &declared_in("../examples"),
        &[(
            3,
            "outer keeps what is inside it in crates/a/examples, among the examples",
        )],
    );
    assert_refused_for(
        &declared_in("/srv"),
        &[(
            3,
            "outer keeps what is inside it in /srv: outside the directories",
        )],
    );
    assert_refused_for(
        &declared_in("/"),
        &[(
            3,
            "outer keeps what is inside it in /: outside the directories",
        )],
    );
    assert_refused_for(
        &declared_in("../../.."),
        &[(
            3,
            "outer keeps what is inside it in the root of the workspace: outside",
        )],
    );
    for (source, expected) in [
        // Outside what is measured there is no limit of tests either.
        (
            "#[cfg(test)]\n#[path = \"../../../vendor\"]\nmod outer {}",
            [(3, OUTSIDE)],
        ),
        (
            "#[cfg_attr(test, path = \"../../../vendor\")]\nmod outer {}",
            [(2, OUTSIDE)],
        ),
        (
            "mod outer {\n    #![path = \"../../../vendor\"]\n}",
            [(1, OUTSIDE)],
        ),
        // Chosen for a build that is no build of tests alone: code is read from it.
        (
            "#[cfg_attr(unix, path = \"tests\")]\nmod outer {}",
            [(
                2,
                "outer keeps what is inside it in crates/a/src/tests, under a directory `tests`",
            )],
        ),
        // By its name below a directory that was named, a module can still land among
        // the examples.
        (
            "#[path = \"..\"]\nmod outer {\n    mod examples {}\n}",
            [(
                3,
                "examples keeps what is inside it in crates/a/examples, among the examples",
            )],
        ),
    ] {
        assert_refused_for(source, &expected);
    }
}

#[test]
fn what_is_declared_below_a_refused_directory_is_refused_as_well() {
    const OUTER: &str = "outer keeps what is inside it in ";
    for (source, expected) in [
        (
            "#[path = \"../../../vendor\"]\nmod outer {\n    mod big;\n}",
            vec![
                (2, "outer keeps what is inside it in vendor: outside"),
                (3, "big is kept in big.rs, read as vendor/big.rs: outside"),
            ],
        ),
        (
            "#[path = \"../../../vendor\"]\nmod outer {\n    mod inner { mod big; }\n}",
            vec![
                (2, "outer keeps what is inside it in vendor: outside"),
                (3, "inner keeps what is inside it in vendor/inner: outside"),
                (
                    3,
                    "big is kept in big.rs, read as vendor/inner/big.rs: outside",
                ),
            ],
        ),
        (
            "#[cfg_attr(unix, path = \"../../../vendor\")]\nmod outer {\n    mod big;\n}",
            vec![
                (2, "outer keeps what is inside it in vendor: outside"),
                (3, "big is kept in big.rs, read as vendor/big.rs: outside"),
            ],
        ),
        (
            "#[path = \"/srv\"]\nmod outer {\n    mod big;\n}",
            vec![
                (2, "outer keeps what is inside it in /srv: outside"),
                (3, "big is kept in big.rs, read as /srv/big.rs: outside"),
            ],
        ),
        (
            "#[path = \"tests\"]\nmod outer {\n    mod big;\n}",
            vec![
                (
                    2,
                    "outer keeps what is inside it in crates/a/src/tests, under a directory",
                ),
                (3, "big is kept in big.rs, under a directory `tests`"),
            ],
        ),
        (
            "#[path = \"../examples\"]\nmod outer {\n    mod big;\n}",
            vec![
                (
                    2,
                    "outer keeps what is inside it in crates/a/examples, among the examples",
                ),
                (3, "big is kept in big.rs, among the examples of a crate"),
            ],
        ),
    ] {
        assert!(expected[0].1.starts_with(OUTER), "{source}");
        assert_refused_for(source, &expected);
    }
}

#[test]
fn a_module_whose_every_path_is_conditional_is_judged_by_its_name_as_well() {
    // A build that takes none of the conditions reads the module by its name, below
    // the directory that was named: `vendor/big.rs`, whatever the `#[path]` says.
    assert_refused_for(
        "#[path = \"../../../vendor\"]\nmod outer {\n    \
         #[cfg_attr(any(), path = \"../crates/a/src/real.rs\")]\n    mod big;\n}",
        &[
            (2, "outer keeps what is inside it in vendor: outside"),
            (4, "big is kept in big.rs, read as vendor/big.rs: outside"),
        ],
    );
    // The directory is one of tests, read by a build of tests alone, and the module is
    // code: by its name it is under `tests`, though its `#[path]` leads out of there.
    assert_refused_for(
        "#[cfg_attr(test, path = \"tests\")]\nmod outer {\n    \
         #[cfg_attr(any(), path = \"../real.rs\")]\n    mod big;\n}",
        &[(4, "big is kept in big.rs, under a directory `tests`")],
    );
    for (source, what) in [
        (
            "#[cfg_attr(test, path = \"tests\")]\nmod outer {\n    \
             #[cfg_attr(unix, path = \"../unix.rs\")]\n    #[path = \"../other.rs\"]\n    \
             mod big;\n}",
            "one of its paths holds in every build, so no build reads it by its name",
        ),
        (
            "#[path = \"named\"]\nmod outer {\n    \
             #[cfg_attr(unix, path = \"unix.rs\")]\n    mod big;\n}",
            "by its name it is in a directory that is measured",
        ),
        (
            "#[cfg_attr(unix, path = \"unix.rs\")]\nmod big;",
            "no directory was named: by its name it is beside the file",
        ),
    ] {
        assert_eq!(refused(CODE, source), Vec::<String>::new(), "{what}");
    }
}

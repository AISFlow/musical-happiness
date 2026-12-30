//! Where a `#[path]` is read from inside an inline module: the directory the compiler
//! reads it from, as rustc 1.100 was asked for each case here.

use super::{CODE, measure_all, refused};
use crate::files::testing::{scratch, write};

/// A file that is a module's own: its name comes before the name of an inline module.
const MODULE_FILE: &str = "crates/a/src/app.rs";

/// What a refusal says of a file outside the directories the step measures.
const NOT_MEASURED: &str = "outside the directories that are measured";

/// A file of another crate, from a directory `steps` directories below `crates`.
fn up(steps: usize) -> String {
    format!("{}b/src/shared.rs", "../".repeat(steps))
}

/// The module `shared`, kept in `path`, inside the inline module `inner`.
fn inline(path: &str) -> String {
    format!("mod inner {{\n    #[path = {path:?}]\n    mod shared;\n}}")
}

/// Holds that the modules written where `around` has its `{}` are read from a
/// directory `depth` directories below the workspace root, in the file `file`: a path
/// that many steps up but one stays in `crates`, and one step more leaves it.
#[track_caller]
fn assert_read_at(depth: usize, file: &str, around: &str) {
    let inside = |steps: usize| {
        let declared = format!("#[path = {:?}]\nmod shared;", up(steps));
        around.replacen("{}", &declared, 1)
    };
    assert_eq!(
        refused(file, &inside(depth - 1)),
        Vec::<String>::new(),
        "{file}: {around}: {} steps up are `crates`",
        depth - 1
    );
    let problems = refused(file, &inside(depth));
    assert_eq!(problems.len(), 1, "{file}: {around}: {problems:?}");
    assert!(
        problems[0].contains("read as b/src/shared.rs") && problems[0].contains(NOT_MEASURED),
        "{file}: {around}: {depth} steps up are the workspace: {problems:?}"
    );
}

#[test]
fn a_path_inside_an_inline_module_is_read_from_the_directory_of_that_module() {
    assert_eq!(
        refused(CODE, &inline("../../../b/src/shared.rs")),
        Vec::<String>::new(),
        "crates/a/src/inner/../../../b is a crate beside this one"
    );
    let problems = refused(CODE, &inline("../../../../vendor/shared.rs"));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with(
            "crates/a/src/lib.rs:3: the module shared is kept in ../../../../vendor/shared.rs, \
             read as vendor/shared.rs: outside the directories that are measured"
        ),
        "{problems:?}"
    );
    for (depth, file, around) in [
        (3, CODE, "{}"),
        (4, CODE, "mod inner { {} }"),
        (5, CODE, "mod outer { mod inner { {} } }"),
        (4, CODE, "mod r#type { {} }"),
        (3, MODULE_FILE, "{}"),
        (5, MODULE_FILE, "mod inner { {} }"),
        (6, MODULE_FILE, "mod outer { mod inner { {} } }"),
        (5, "crates/a/src/app/mod.rs", "mod inner { {} }"),
        (5, "crates/a/src/build.rs", "mod inner { {} }"),
        (6, "crates/a/tests/api/scenes.rs", "mod inner { {} }"),
    ] {
        assert_read_at(depth, file, around);
    }
}

#[test]
fn the_root_of_a_program_is_read_as_the_module_of_its_directory() {
    for (depth, file) in [
        (4, "crates/a/src/main.rs"),
        (4, "crates/a/tests/api.rs"),
        (4, "crates/a/examples/demo.rs"),
        (4, "crates/a/benches/speed.rs"),
        (5, "crates/a/src/bin/tool.rs"),
        (3, "crates/a/build.rs"),
        (5, "crates/a/tests/api/main.rs"),
    ] {
        assert_read_at(depth, file, "mod inner { {} }");
    }
}

#[test]
fn inside_a_block_the_name_of_the_file_is_not_a_directory() {
    for (depth, around) in [
        (4, "fn body() { mod inner { {} } }"),
        (4, "const ROWS: usize = { mod inner { {} } 0 };"),
        (4, "impl Ledger { fn body(&self) { mod inner { {} } } }"),
        (6, "mod outer { fn body() { mod inner { {} } } }"),
        (5, "fn body() -> u8 { 0 }\nmod inner { {} }"),
        (3, "fn body() { {} }"),
    ] {
        assert_read_at(depth, MODULE_FILE, around);
    }
}

#[test]
fn a_path_on_an_inline_module_names_the_directory_of_what_is_inside() {
    for (depth, file, around) in [
        (4, MODULE_FILE, "#[path = \"named\"] mod outer { {} }"),
        (
            5,
            MODULE_FILE,
            "#[path = \"named\"] mod outer { mod inner { {} } }",
        ),
        (
            6,
            MODULE_FILE,
            "mod first { #[path = \"named\"] mod outer { {} } }",
        ),
        (
            5,
            MODULE_FILE,
            "#[path = \"deeper/named\"] mod outer { {} }",
        ),
        (3, MODULE_FILE, "#[path = \"../named\"] mod outer { {} }"),
        (4, MODULE_FILE, "mod outer { #![path = \"named\"] {} }"),
        // Chosen for some builds: the others read it by its name, one directory higher.
        (
            4,
            CODE,
            "#[cfg_attr(unix, path = \"deeper/named\")] mod outer { {} }",
        ),
        (
            4,
            CODE,
            "#[cfg_attr(unix, path = \"named\")] mod outer { {} }",
        ),
    ] {
        assert_read_at(depth, file, around);
    }
    // A module inside is where its name says, below the directory that was named.
    for (source, read_as) in [
        (
            "#[path = \"../../../vendor\"]\nmod outer {\n    mod big;\n}",
            "kept in big.rs, read as vendor/big.rs",
        ),
        (
            "#[path = \"../../../vendor\"]\nmod outer {\n    mod inner { mod big; }\n}",
            "kept in big.rs, read as vendor/inner/big.rs",
        ),
        (
            "#[cfg_attr(unix, path = \"../../../vendor\")]\nmod outer {\n    mod big;\n}",
            "kept in big.rs, read as vendor/big.rs",
        ),
        (
            "#[path = \"/srv\"]\nmod outer {\n    mod big;\n}",
            "kept in big.rs, read as /srv/big.rs",
        ),
        (
            "#[path = \"tests\"]\nmod outer {\n    mod big;\n}",
            "kept in big.rs, under a directory `tests`",
        ),
        (
            "#[path = \"../examples\"]\nmod outer {\n    mod big;\n}",
            "kept in big.rs, among the examples of a crate",
        ),
    ] {
        let problems = refused(CODE, source);
        assert_eq!(problems.len(), 1, "{source}: {problems:?}");
        assert!(
            problems[0].starts_with("crates/a/src/lib.rs:3: the module big is")
                && problems[0].contains(read_as),
            "{source}: {problems:?}"
        );
    }
    for (source, what) in [
        (
            "#[path = \"named\"]\nmod outer {\n    mod fine;\n    mod inner { mod fine; }\n}",
            "a directory beside the file",
        ),
        (
            "#[path = \"../../b/src\"]\nmod outer {\n    mod fine;\n}",
            "a directory of another crate",
        ),
        (
            "#[cfg(test)]\n#[path = \"tests\"]\nmod outer {\n    mod scenes;\n}",
            "a directory of tests, for a module of tests",
        ),
        (
            "#[path = \"../../../vendor\"]\nmod outer {\n    fn kept_here() {}\n}",
            "a directory with no module in it keeps no code",
        ),
        ("mod outer {\n    mod fine;\n}", "no directory was named"),
    ] {
        assert_eq!(refused(CODE, source), Vec::<String>::new(), "{what}");
    }
}

/// What the step refuses, whatever the lengths, in a workspace of the files `planted`.
fn refused_in(name: &str, planted: &[(&str, &str)]) -> Vec<String> {
    let root = scratch(name);
    for (file, source) in planted {
        write(&root, file, source);
    }
    let refused = measure_all(&root).expect("the sources read").refused;
    let _ = std::fs::remove_dir_all(&root);
    refused
}

#[test]
fn a_kept_file_has_to_be_where_the_measure_reads_it() {
    const COMMON: &str = "crates/a/tests/shared/common.rs";
    let root = (
        "crates/a/tests/api.rs",
        "#[path = \"shared/common.rs\"]\nmod common;\n",
    );
    let inline = |path: &str| format!("mod inner {{\n    #[path = {path:?}]\n    mod big;\n}}\n");
    let empty = ("xtask/src/main.rs", "fn main() {}\n");

    // The compiler reads a file kept by a `#[path]` as the module of its directory:
    // five steps up from `crates/a/tests/shared/inner` are the workspace, where nothing
    // is measured. By its name the measure reads `crates/a/tests/shared/common/inner`.
    let escaped = inline("../../../../../vendor/big.rs");
    let problems = refused_in(
        "lengths-kept-escapes",
        &[
            root,
            (COMMON, &escaped),
            ("vendor/big.rs", "fn big() {}\n"),
            empty,
        ],
    );
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with(
            "crates/a/tests/shared/common.rs:3: the module big is kept in \
             ../../../../../vendor/big.rs, read as crates/vendor/big.rs, where there is no file"
        ),
        "{problems:?}"
    );

    let beside = inline("big.rs");
    for (name, file, what) in [
        (
            "lengths-kept-by-name",
            "crates/a/tests/shared/common/inner/big.rs",
            "read as the measure reads it",
        ),
        (
            "lengths-kept-as-compiled",
            "crates/a/tests/shared/inner/big.rs",
            "read as the compiler reads it",
        ),
    ] {
        let problems = refused_in(
            name,
            &[root, (COMMON, &beside), (file, "fn big() {}\n"), empty],
        );
        let is_where_it_is_read = file.contains("/common/");
        assert_eq!(
            problems.is_empty(),
            is_where_it_is_read,
            "{what}: {problems:?}"
        );
    }

    // A module by its name, below a directory that an inline module names: the file of
    // that name or the `mod.rs` of its directory.
    let named = "#[path = \"named\"]\nmod outer {\n    mod big;\n}\n";
    for (name, file, is_there) in [
        ("lengths-named-file", "crates/a/src/named/big.rs", true),
        (
            "lengths-named-directory",
            "crates/a/src/named/big/mod.rs",
            true,
        ),
        (
            "lengths-named-elsewhere",
            "crates/a/src/outer/big.rs",
            false,
        ),
    ] {
        let problems = refused_in(name, &[(CODE, named), (file, "fn big() {}\n"), empty]);
        assert_eq!(problems.is_empty(), is_there, "{file}: {problems:?}");
        assert!(
            is_there
                || problems[0].contains(
                    "kept in big.rs, read as crates/a/src/named/big.rs or \
                     crates/a/src/named/big/mod.rs, where there is no file"
                ),
            "{problems:?}"
        );
    }
}

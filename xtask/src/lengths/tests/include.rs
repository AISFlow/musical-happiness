//! The ways to `include!` that are refused, and what only looks like one.

use super::{CODE, refused};

/// Holds that `source` has `include!` refused once, on the line `line`.
#[track_caller]
fn assert_refused_on(line: usize, source: &str) {
    let problems = refused(CODE, source);
    assert_eq!(problems.len(), 1, "{source}: {problems:?}");
    assert!(
        problems[0].starts_with(&format!("{CODE}:{line}: include!")),
        "{source}: {problems:?}"
    );
}

#[test]
fn include_is_refused_by_whatever_path_and_name_it_is_called() {
    for source in [
        "std::include!(\"generated.rs\");",
        "core::include!(\"generated.rs\");",
        "::std::include!(\"generated.rs\");",
        "r#include!(\"generated.rs\");",
        "fn rows() -> Vec<u8> { vec![std::include!(\"rows.rs\")] }",
        "macro_rules! rows { () => { include!(\"rows.rs\") }; }",
        "macro_rules! rows { ($arguments:tt) => { include!$arguments }; }",
    ] {
        assert_refused_on(1, source);
    }
    for (source, what) in [
        (
            "const TEXT: &str = std::include_str!(\"text.txt\");",
            "a text is no code",
        ),
        (
            "const BYTES: &[u8] = ::core::include_bytes!(\"data.bin\");",
            "nor are bytes",
        ),
        (
            "fn include() {}\nfn call() { include(); assert!(true, \"include!\"); }",
            "a function of the name, and the name in a text",
        ),
        (
            "fn f(include: u8) { assert!(include != 0, \"{}\", !include); }",
            "a value of the name compared or negated inside a macro",
        ),
        (
            "fn f(include: u8, other: u8) { assert!(include!=other); }",
            "compared with no space around the mark",
        ),
    ] {
        assert_eq!(refused(CODE, source), Vec::<String>::new(), "{what}");
    }
}

#[test]
fn an_include_inside_another_macro_is_refused_on_its_own_line() {
    assert_refused_on(
        4,
        "macro_rules! rows {\n    () => {\n        const ROWS: &[u8] = &[\n            \
         include!(\"rows.rs\"),\n        ];\n    };\n}",
    );
    assert_refused_on(
        3,
        "fn rows() -> Vec<u8> {\n    vec![\n        std::include!(\"rows.rs\"),\n    ]\n}",
    );
    let problems = refused(
        CODE,
        "macro_rules! both {\n    () => {\n        include!(\"one.rs\");\n        \
         include!(\"other.rs\");\n    };\n}",
    );
    assert_eq!(problems.len(), 2, "each call is refused: {problems:?}");
    assert!(
        problems[0].starts_with("crates/a/src/lib.rs:3: include!")
            && problems[1].starts_with("crates/a/src/lib.rs:4: include!"),
        "{problems:?}"
    );
}

#[test]
fn the_macro_imported_under_another_name_is_refused() {
    for source in [
        "use std::include as bring;",
        "use core::include as bring;",
        "use ::std::include as bring;",
        "use ::core::include as bring;",
        "use include as bring;",
        "use std::{fmt, include as bring};",
        "use std::prelude::v1::include as bring;",
        "pub(crate) use core::prelude::rust_2024::{include as bring};",
        "use r#std::r#include as bring;",
    ] {
        assert_refused_on(1, source);
    }
    assert_refused_on(3, "use std::{\n    fmt,\n    include as bring,\n};");
    for (source, what) in [
        ("use std::include;", "the macro imported by its own name"),
        (
            "use crate::filter::include as includes_record;",
            "a function of the crate, of that name",
        ),
        (
            "use super::include as keeps;\nuse self::rules::include as rule;",
            "one of the module above, and one of a module below",
        ),
        (
            "use filters::{exclude, include as keeps};",
            "one of another crate, among others",
        ),
        (
            "use std::fmt as include;",
            "another item imported under the name",
        ),
    ] {
        assert_eq!(refused(CODE, source), Vec::<String>::new(), "{what}");
    }
}

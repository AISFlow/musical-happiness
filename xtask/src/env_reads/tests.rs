use super::*;
use crate::guard::assert_places;

/// What a probe that passes finds.
const NONE: [String; 0] = [];

const DOCUMENTED: &str = "| `FVOCI_PORT` | the port |";

fn places(module: &[&str], text: &str) -> Vec<String> {
    let module = module.iter().map(|name| (*name).to_owned()).collect();
    let source =
        Source::parse("crates/x/src/probe.rs", module, text.to_owned()).expect("the probe parses");
    find(&[source], DOCUMENTED)
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn a_read_outside_the_loader_is_refused() {
    for text in [
        "fn a() { let _ = std::env::var(\"FVOCI_PORT\"); }",
        "fn a() { std::env::var_os(\"X\"); }",
        "use std::env;\nfn a() { env::vars(); }",
        "use std::env::var;\nfn a() {}",
        "fn a() { tracing_subscriber::EnvFilter::try_from_env(\"FVOCI_PORT\"); }",
        "fn a() { let v = vec![std::env::var(\"FVOCI_PORT\")]; }",
        "fn a() { tracing::info!(\"{:?}\", ::std::env::var_os(\"X\")); }",
        "use std::env as process_env;\nfn a() { process_env::var(\"FVOCI_PORT\"); }",
        "fn a() { e::var_os(\"X\"); }\nuse std::{env as e, io};",
        "use std::env::{self as e};\nfn a() { e::vars(); }",
        "use std::env as e;\nfn a() { tracing::info!(\"{:?}\", e::var(\"X\")); }",
    ] {
        let found = places(&["fvoci_server", "app", "probe"], text);
        assert_eq!(found.len(), 1, "{text}: {found:?}");
        assert!(
            found[0].starts_with("crates/x/src/probe.rs:")
                && found[0].contains("reads the environment"),
            "{found:?}"
        );
    }
    // The import of a read is one, and the renamed call another.
    assert_places(
        &places(
            &["fvoci_server", "app", "probe"],
            "use std::env::var as v;\nfn a() { v(\"FVOCI_PORT\"); }",
        ),
        &[
            ("crates/x/src/probe.rs:1", "std::env::var"),
            ("crates/x/src/probe.rs:2", "v (std::env::var)"),
        ],
    );
    // A name is bound in its module: another module's binding of it is another name.
    assert_places(
        &places(
            &["fvoci_server", "app", "probe"],
            "mod a {\n    use std::env as m;\n    fn b() { m::var_os(\"X\"); }\n}\n\
             mod c {\n    use std::io as m;\n}\n",
        ),
        &[("crates/x/src/probe.rs:3", "m::var_os (std::env::var_os)")],
    );
}

#[test]
fn a_name_stands_for_what_its_scope_binds() {
    let app = ["fvoci_server", "app", "probe"];
    let elsewhere = "mod a {\n    use std::env as m;\n}\n\
                     mod b {\n    use crate::app as m;\n    fn c() { m::var(\"x\"); }\n}\n";
    assert_eq!(places(&app, elsewhere), NONE, "m is crate::app in b");
    let blocks = "fn a() {\n    use std::env as m;\n    m::var(\"X\");\n}\n\
                  fn b() {\n    m::var(\"X\");\n}\nmod m {\n    pub fn var(_: &str) {}\n}\n";
    assert_places(
        &places(&app, blocks),
        &[("crates/x/src/probe.rs:3", "std::env::var")],
    );
    let inner = "use std::env as e;\nfn a() {\n    if true {\n        \
                 e::var(\"X\");\n    }\n}\n";
    assert_places(
        &places(&app, inner),
        &[("crates/x/src/probe.rs:4", "e::var")],
    );
}

#[test]
fn globs_and_aliases_of_aliases_are_followed() {
    let app = ["fvoci_server", "app", "probe"];
    let glob = "use std::env::*;\nfn a() { var(\"X\"); }\n";
    assert_places(
        &places(&app, glob),
        &[("crates/x/src/probe.rs:2", "var (std::env::var)")],
    );
    let twice = "use std::env as e;\nuse e::var as v;\nfn a() { v(\"X\"); }\n";
    assert_places(
        &places(&app, twice),
        &[
            ("crates/x/src/probe.rs:2", "e::var (std::env::var)"),
            ("crates/x/src/probe.rs:3", "v (std::env::var)"),
        ],
    );
    let cycle = "use a::b as a;\nfn c() { a::var(\"X\"); }\n";
    assert_eq!(places(&app, cycle), NONE, "a name bound to itself ends");
}

#[test]
fn an_item_of_the_scope_hides_what_a_glob_brings() {
    let app = ["fvoci_server", "app", "probe"];
    let shadowed = "use std::env::*;\nfn var(_: &str) {}\nfn f() { var(\"X\"); }\n";
    assert_eq!(places(&app, shadowed), NONE, "var is the module's own");
    let in_block = "use std::env::*;\nfn f() {\n    fn var(_: &str) {}\n    var(\"X\");\n}\n";
    assert_eq!(places(&app, in_block), NONE, "var is the block's own");
    let unit = "use std::env::*;\nstruct var;\nfn f() { var(\"X\"); }\n";
    assert_eq!(
        places(&app, unit),
        NONE,
        "a unit struct's name is a value's"
    );
    // A type, a module or a macro of the name hides no function: a name called is a
    // value's.
    for other in [
        "type var = ();",
        "struct var {}",
        "mod var {}",
        "macro_rules! var { () => {}; }",
    ] {
        let not_shadowed =
            format!("use std::env::*;\n{other}\nfn f() {{ let value = var(\"X\"); }}\n");
        assert_places(
            &places(&app, &not_shadowed),
            &[("crates/x/src/probe.rs:3", "var (std::env::var)")],
        );
    }
    // And a module hides the first name of a longer path.
    let module = "use std::env as e;\nmod child {\n    use super::*;\n    \
                  mod e { pub fn var(_: &str) {} }\n    fn f() { e::var(\"X\"); }\n}\n";
    assert_eq!(places(&app, module), NONE, "e is the child's own module");
}

#[test]
fn a_parameter_or_a_let_hides_what_a_glob_brings_from_where_it_is_bound() {
    let app = ["fvoci_server", "app", "probe"];
    for hidden in [
        "use std::env::*;\nfn f(var: fn(&str)) { var(\"X\"); }\n",
        "use std::env::*;\nfn f((var, _): (fn(&str), u8)) {\n    { var(\"X\"); }\n}\n",
        "use std::env::*;\nstruct S;\nimpl S {\n    fn m(&self, var: fn(&str)) { var(\"X\"); }\n}\n",
        "use std::env::*;\ntrait T {\n    fn m(var: fn(&str)) { var(\"X\"); }\n}\n",
        "use std::env::*;\nfn f() {\n    let g = |var: fn(&str)| var(\"X\");\n}\n",
        "use std::env::*;\nfn f() {\n    let var = |s: &str| s.len();\n    var(\"X\");\n}\n",
        "use std::env::*;\nfn f(var: fn(&str)) {\n    let g = || var(\"X\");\n}\n",
    ] {
        assert_eq!(places(&app, hidden), NONE, "{hidden}");
    }
    // Before its `let`, in its own initializer, past the closure that took it, and in a
    // function of the block written before the `let`, the name is the glob's. (An item
    // cannot use a local around it at all: rustc refuses one that tries, E0434.)
    for read in [
        "use std::env::*;\nfn f() {\n    var(\"X\");\n    let var = 1;\n}\n",
        "use std::env::*;\nfn f() {\n    let var = var(\"X\");\n}\n",
        "use std::env::*;\nfn f() {\n    let g = |var: u8| var;\n    var(\"X\");\n}\n",
        "use std::env::*;\nfn f() {\n    fn g() { var(\"X\"); }\n    let var = 1;\n}\n",
        // What a type of the `let` binds is its block's, not the function's.
        "use std::env::*;\nfn f() {\n    let b: [u8; { let var = 1; var }] = [0];\n    var(\"X\");\n}\n",
        // A value hides no module: the glob opens `std::env`.
        "use std::env as e;\nfn f() {\n    let e = ();\n    use e::*;\n    var(\"X\");\n}\n",
    ] {
        let found = places(&app, read);
        assert_eq!(found.len(), 1, "{read}: {found:?}");
        assert!(
            found[0].contains("var (std::env::var)"),
            "{read}: {found:?}"
        );
    }
}

#[test]
fn what_an_if_let_a_while_let_a_for_or_an_arm_binds_hides_a_glob_where_it_is_seen() {
    let app = ["fvoci_server", "app", "probe"];
    for hidden in [
        "use std::env::*;\nfn f(o: Option<fn(&str)>) {\n    if let Some(var) = o { var(\"X\"); }\n}\n",
        "use std::env::*;\nfn f(mut o: Option<fn(&str)>) {\n    while let Some(var) = o.take() { var(\"X\"); }\n}\n",
        "use std::env::*;\nfn f(xs: Vec<fn(&str)>) {\n    for var in xs { var(\"X\"); }\n}\n",
        "use std::env::*;\nfn f(x: fn(&str)) {\n    match x { var => var(\"X\") }\n}\n",
        "use std::env::*;\nfn f(x: fn(&str)) {\n    match x { var if true => var(\"X\"), _ => {} }\n}\n",
        "use std::env::*;\nfn f(o: Option<Option<fn(&str)>>) {\n    if let Some(a) = o && let Some(var) = a { var(\"X\"); }\n}\n",
    ] {
        assert_eq!(places(&app, hidden), NONE, "{hidden}");
    }
    // In its scrutinee or what the loop goes over, in the `else`, in another arm and after
    // it, the name is the glob's.
    for read in [
        "use std::env::*;\nfn f() {\n    if let Some(var) = var(\"X\").ok() { let _ = var; }\n}\n",
        "use std::env::*;\nfn f(o: Option<u8>) {\n    if let Some(var) = o { let _ = var; } else { var(\"X\"); }\n}\n",
        "use std::env::*;\nfn f(o: Option<u8>) {\n    if let Some(var) = o { let _ = var; }\n    var(\"X\");\n}\n",
        "use std::env::*;\nfn f(mut o: Option<u8>) {\n    while let Some(var) = o.take() { let _ = var; }\n    var(\"X\");\n}\n",
        "use std::env::*;\nfn f() {\n    for var in var(\"X\") { let _ = var; }\n}\n",
        "use std::env::*;\nfn f(xs: Vec<u8>) {\n    for var in xs { let _ = var; }\n    var(\"X\");\n}\n",
        "use std::env::*;\nfn f(o: Option<u8>) {\n    match o { Some(var) => { let _ = var; } None => { var(\"X\"); } }\n}\n",
        "use std::env::*;\nfn f() {\n    match var(\"X\") { var => { let _ = var; } }\n}\n",
    ] {
        let found = places(&app, read);
        assert_eq!(found.len(), 1, "{read}: {found:?}");
        assert!(
            found[0].contains("var (std::env::var)"),
            "{read}: {found:?}"
        );
    }
}

#[test]
fn super_reads_the_names_of_the_module_around_and_nothing_else_does() {
    let app = ["fvoci_server", "app", "probe"];
    let glob =
        "use std::env as e;\nmod child {\n    use super::*;\n    fn f() { e::var(\"X\"); }\n}\n";
    assert_places(
        &places(&app, glob),
        &[("crates/x/src/probe.rs:4", "e::var (std::env::var)")],
    );
    let named =
        "use std::env as e;\nmod child {\n    use super::e;\n    fn f() { e::var(\"X\"); }\n}\n";
    assert_places(
        &places(&app, named),
        &[("crates/x/src/probe.rs:4", "e::var (std::env::var)")],
    );
    let twice = "use std::env as e;\nmod a {\n    mod b {\n        \
                 fn f() { super::super::e::var(\"X\"); }\n    }\n}\n";
    assert_places(
        &places(&app, twice),
        &[(
            "crates/x/src/probe.rs:4",
            "super::super::e::var (std::env::var)",
        )],
    );
    let unseen = "use std::env as e;\nmod child {\n    fn f() { e::var(\"X\"); }\n}\n";
    assert_eq!(
        places(&app, unseen),
        NONE,
        "a module sees its parent through super alone"
    );
}

#[test]
fn the_loader_a_programs_root_and_tests_may_read() {
    let read = "fn a() { std::env::var(\"FVOCI_PORT\"); }";
    assert_eq!(places(&["fvoci_server", "config"], read), NONE);
    assert_eq!(places(&["fvoci_server", "config", "mail"], read), NONE);
    assert_eq!(places(&["fvoci_server", "main"], read), NONE);
    let tested = "#[cfg(test)]\nmod tests { fn a() { std::env::var(\"X\"); } }";
    assert_eq!(places(&["fvoci_server", "app"], tested), NONE);
    let not_a_read = "fn a() { let env = 1; std::env::temp_dir(); }";
    assert_eq!(places(&["fvoci_server", "app"], not_a_read), NONE);
}

#[test]
fn a_variable_the_document_does_not_name_is_refused() {
    let found = places(
        &["fvoci_server", "config"],
        "const A: &str = \"FVOCI_HIDDEN\";\nfn b() { tracing::info!(\"{}\", \"FVOCI_TOO\"); }",
    );
    assert_places(
        &found,
        &[
            ("crates/x/src/probe.rs:1", "FVOCI_HIDDEN is not in"),
            ("crates/x/src/probe.rs:2", "FVOCI_TOO is not in"),
        ],
    );
    assert_eq!(
        places(
            &["fvoci_server", "config"],
            "const A: &str = \"FVOCI_PORT\";"
        ),
        NONE
    );
    // A part of a documented name is not documented.
    assert_places(
        &places(
            &["fvoci_server", "config"],
            "const A: &str = \"FVOCI_POR\";",
        ),
        &[("crates/x/src/probe.rs:1", "FVOCI_POR is not in")],
    );
    assert_eq!(
        places(
            &["fvoci_server", "config"],
            "const A: &str = \"FVOCI_ is\";"
        ),
        NONE
    );
}

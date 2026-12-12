//! What the readers' children may touch.
//!
//! - The kernel's files: of confine's code only `fvoci_confine::kernel` reads or writes
//!   a file, and only by the two calls its entry lists.
//! - SQLite: of the whole workspace, only the child that reads a member's Anki
//!   collection in a process of its own, and the tests' writer of collections, name
//!   `rusqlite`. The parent, and so the server, opens no connection, and of the server
//!   only `main` names the child's entry.

use super::super::{Sources, layer_of};
use super::{broken, broken_in};
use crate::files::testing::{scratch, write};

/// A read of a file of the kernel.
const READS: &str =
    "fn f() -> Option<String> { std::fs::read_to_string(\"/proc/self/cgroup\").ok() }\n";

/// A write of a file of the kernel.
const WRITES: &str =
    "fn g() -> std::io::Result<()> { std::fs::write(\"/proc/self/oom_score_adj\", \"1000\") }\n";

#[test]
fn only_the_kernel_module_of_confine_reads_or_writes_a_file() {
    let name = |path| layer_of(path).map(|layer| layer.name);
    assert_eq!(name("fvoci_confine::kernel"), Some("kernel_files"));
    assert_eq!(name("fvoci_confine::kernel::tests"), Some("kernel_files"));
    assert_eq!(name("fvoci_confine::memory"), Some("confine"));
    assert_eq!(
        name("fvoci_confine::kernels"),
        Some("confine"),
        "a whole name"
    );
    for source in [READS, WRITES] {
        assert_eq!(
            broken("fvoci_confine::kernel", source),
            Vec::<String>::new(),
            "{source}"
        );
    }
    assert_eq!(
        broken("fvoci_confine::memory", READS),
        ["confine>no layer std::fs::read_to_string"]
    );
    assert_eq!(
        broken("fvoci_confine", WRITES),
        ["confine>no layer std::fs::write"],
        "the crate's root"
    );
    assert_eq!(
        broken(
            "fvoci_confine::steps",
            "use std::fs::{self, File};\n\
             fn f() { let _ = File::open(\"x\"); let _ = fs::read_dir(\"/\"); \
             let _ = tokio::fs::read(\"x\"); }",
        ),
        [
            "confine>no layer std::fs",
            "confine>no layer std::fs::File",
            "confine>no layer std::fs::File::open",
            "confine>no layer std::fs::read_dir",
            "confine>no layer tokio::fs::read",
        ],
        "a file, a directory, a read of the runtime's"
    );
    assert_eq!(
        broken(
            "fvoci_confine::kernel",
            "fn f() { let _ = std::fs::File::open(\"/proc/self/cgroup\"); \
             let _ = std::fs::read(\"/etc/passwd\"); }",
        ),
        [
            "kernel_files>no layer std::fs::File::open",
            "kernel_files>no layer std::fs::read",
        ],
        "the kernel's module itself has the two calls alone"
    );
}

#[test]
fn a_second_file_of_confine_that_reads_a_file_is_found() {
    let root = scratch("layers-kernel-files");
    for member in [
        "server",
        "store",
        "collab",
        "webdav",
        "model",
        "analyzer",
        "pdf-text",
        "anki-collection",
        "ocr-lane",
    ] {
        write(&root, &format!("crates/{member}/src/lib.rs"), "");
    }
    write(
        &root,
        "crates/confine/src/lib.rs",
        "mod kernel;\nmod memory;\n",
    );
    write(
        &root,
        "crates/confine/src/kernel.rs",
        &format!("{READS}{WRITES}"),
    );
    let found = || -> Vec<String> {
        Sources::read(&root)
            .expect("the sources read")
            .violations()
            .iter()
            .map(|violation| format!("{}:{} {}", violation.file, violation.line, violation.named))
            .collect()
    };
    write(
        &root,
        "crates/confine/src/memory.rs",
        "fn h() -> Option<String> { crate::kernel::f() }\n",
    );
    assert_eq!(
        found(),
        Vec::<String>::new(),
        "confine asks the kernel's module"
    );
    write(
        &root,
        "crates/confine/src/memory.rs",
        &format!("fn h() -> Option<String> {{ crate::kernel::f() }}\n{READS}"),
    );
    assert_eq!(
        found(),
        ["crates/confine/src/memory.rs:2 std::fs::read_to_string"]
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A connection opened.
const OPENS: &str = "fn f() { let _ = rusqlite::Connection::open_in_memory(); }\n";

#[test]
fn only_the_child_and_the_tests_writer_of_collections_name_sqlite() {
    let name = |path| layer_of(path).map(|layer| layer.name);
    assert_eq!(
        name("fvoci_anki_collection::child::read::notes"),
        Some("anki_child")
    );
    assert_eq!(
        name("fvoci_anki_collection::fixtures"),
        Some("anki_fixtures")
    );
    assert_eq!(
        name("fvoci_anki_collection::parent"),
        Some("anki_collection")
    );
    assert_eq!(
        name("fvoci_anki_collection::children"),
        Some("anki_collection"),
        "a whole name"
    );
    for module in [
        "fvoci_anki_collection::child::read",
        "fvoci_anki_collection::child::read::tests",
        "fvoci_anki_collection::fixtures",
    ] {
        assert_eq!(broken(module, OPENS), Vec::<String>::new(), "{module}");
    }
    for module in [
        "fvoci_anki_collection",
        "fvoci_anki_collection::parent",
        "fvoci_anki_collection::parent::exchange",
        "fvoci_anki_collection::wire",
    ] {
        assert_eq!(
            broken(module, OPENS),
            ["anki_collection>sqlite rusqlite::Connection::open_in_memory"],
            "{module}"
        );
    }
    assert_eq!(
        broken("fvoci_anki_collection::parent", "use rusqlite::Connection;"),
        ["anki_collection>sqlite rusqlite::Connection"],
        "an import"
    );
    assert_eq!(
        broken("fvoci_server::app::migration_hub::inspect", OPENS),
        ["logic>sqlite rusqlite::Connection::open_in_memory"],
        "the server's inspection"
    );
}

#[test]
fn of_the_child_only_its_tests_name_the_writer_of_collections() {
    let uses = "fn f() { let _ = crate::fixtures::base(); }\n";
    assert_eq!(
        broken("fvoci_anki_collection::child::read::tests", uses),
        Vec::<String>::new()
    );
    assert_eq!(
        broken("fvoci_anki_collection::child::read", uses),
        ["anki_child>anki_fixtures fvoci_anki_collection::fixtures::base"]
    );
}

#[test]
fn of_the_server_only_main_names_the_childs_entry() {
    let crate_root = (
        "fvoci_anki_collection",
        "mod child;\npub use child::run_if_child;\n",
    );
    let child = (
        "fvoci_anki_collection::child",
        "pub fn run_if_child() -> Option<u8> { None }\n",
    );
    let runs = "fn f() { let _ = fvoci_anki_collection::run_if_child(); }\n";
    for (module, refused) in [
        ("fvoci_server", Vec::<&str>::new()),
        (
            "fvoci_server::app::migration_hub::inspect",
            vec!["logic>anki_child fvoci_anki_collection::child::run_if_child"],
        ),
    ] {
        assert_eq!(
            broken_in(&[crate_root, child, (module, runs)], module),
            refused,
            "{module}"
        );
    }
}

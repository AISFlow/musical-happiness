//! A workspace on disk with uses planted in it: the step reads its manifests and its
//! sources as it reads the workspace's own.

use super::super::{Sources, run, undecided_dependencies};
use crate::files::testing::{scratch, write};

/// A workspace with two planted violations: the HTTP layer calls the store, and the
/// logic names a type of axum.
fn planted_workspace(name: &str) -> std::path::PathBuf {
    let root = scratch(name);
    write(
        &root,
        "crates/server/src/lib.rs",
        "pub mod api; pub mod app;",
    );
    write(
        &root,
        "crates/server/src/api/mod.rs",
        "use crate::app::App;\nasync fn handler(app: App) {\n    app.store().purge().await;\n}\n",
    );
    write(
        &root,
        "crates/server/src/app.rs",
        "use fvoci_store::Store;\nuse axum::response::Response;\n",
    );
    for member in ["store", "collab", "webdav"] {
        write(
            &root,
            &format!("crates/{member}/src/lib.rs"),
            "use fvoci_model::Board;",
        );
    }
    for member in ["model", "analyzer", "pdf-text", "ocr-lane"] {
        write(&root, &format!("crates/{member}/src/lib.rs"), "");
    }
    // The modules of the kernel's files and of SQLite are in the table, as a server's
    // modules are.
    write(&root, "crates/confine/src/lib.rs", "mod kernel;");
    write(&root, "crates/confine/src/kernel.rs", "");
    write(
        &root,
        "crates/anki-collection/src/lib.rs",
        "mod child;
mod fixtures;",
    );
    for module in ["child", "fixtures"] {
        write(
            &root,
            &format!("crates/anki-collection/src/{module}.rs"),
            "",
        );
    }
    root
}

#[test]
fn a_planted_violation_is_found_in_a_workspace() {
    let root = planted_workspace("layers-workspace");
    // `main` (HTTP) may start the PDF reader's child, but not read a PDF itself.
    write(
        &root,
        "crates/server/src/main.rs",
        "use fvoci_pdf_text::run_if_child;\nuse pdf_oxide::PdfDocument;\n",
    );
    let found: Vec<String> = Sources::read(&root)
        .expect("the sources read")
        .violations()
        .iter()
        .map(|violation| format!("{}:{} {}", violation.file, violation.line, violation.named))
        .collect();
    assert_eq!(
        found,
        [
            "crates/server/src/api/mod.rs:3 .store().purge",
            "crates/server/src/app.rs:2 axum::response::Response",
            "crates/server/src/main.rs:2 pdf_oxide::PdfDocument",
        ]
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_step_fails_a_workspace_for_any_use_that_breaks_the_rule() {
    let root = planted_workspace("layers-step");
    for (member, dependencies) in [
        (
            "server",
            "fvoci-store.workspace = true\naxum = \"1\"\ntokio = { version = \"1\" }",
        ),
        ("store", "sqlx.workspace = true"),
        ("collab", "yrs.workspace = true"),
        ("webdav", "quick-xml.workspace = true"),
        ("model", ""),
        ("analyzer", "lindera.workspace = true"),
        ("pdf-text", "pdf_oxide.workspace = true"),
        ("anki-collection", "rusqlite.workspace = true"),
        ("confine", "seccompiler.workspace = true"),
        ("ocr-lane", "ort.workspace = true\nimage.workspace = true"),
    ] {
        write(
            &root,
            &format!("crates/{member}/Cargo.toml"),
            &format!(
                "[package]\nname = \"x\"\n\n[dependencies]\n{dependencies}\n\n[dev-dependencies]\nunplaced = \"1\"\n"
            ),
        );
    }
    for module in [
        "ai",
        "auth",
        "collab",
        "collab_worker",
        "config",
        "egress",
        "error",
        "file_text",
        "geo",
        "metrics",
        "permissions",
        "realtime",
        "scheduler",
        "search",
        "storage",
        "webhook",
    ] {
        write(&root, &format!("crates/server/src/{module}.rs"), "");
    }
    write(
        &root,
        "crates/server/src/lib.rs",
        "mod ai; pub mod api; pub mod app; mod auth; mod collab; mod collab_worker; mod config; \
         mod egress; mod error; pub mod file_text; mod geo; mod metrics; mod permissions; mod realtime; mod scheduler; \
         mod search; mod storage; mod webhook;",
    );
    run(&root).expect_err("the planted uses fail the step");
    write(
        &root,
        "crates/server/src/api/mod.rs",
        "use crate::app::App;\nasync fn handler(app: App) {\n    app.purge().await;\n}\n",
    );
    run(&root).expect_err("one use is enough to fail the step");
    write(
        &root,
        "crates/server/src/app.rs",
        "use fvoci_store::Store;\n",
    );
    run(&root).expect("nothing breaks the rule");
    std::fs::remove_file(root.join("crates/server/src/webhook.rs")).expect("the file is removed");
    write(
        &root,
        "crates/server/src/lib.rs",
        "pub mod api; pub mod app; mod auth; mod config; mod egress; mod error; mod metrics; mod permissions; \
         mod realtime; mod scheduler; mod storage;",
    );
    run(&root).expect_err("a module of the table that is gone fails the step");

    write(&root, "crates/server/src/webhook.rs", "");
    write(
        &root,
        "crates/server/src/lib.rs",
        "mod ai; pub mod api; pub mod app; mod auth; mod collab; mod collab_worker; mod config; \
         mod egress; mod error; pub mod file_text; mod geo; mod metrics; mod permissions; mod realtime; mod scheduler; \
         mod search; mod storage; mod webhook;",
    );
    run(&root).expect("the module is back");
    write(
        &root,
        "crates/store/Cargo.toml",
        "[dependencies]\n# a comment\nsqlx.workspace = true\nbrand-new = \"1\"\n",
    );
    assert_eq!(
        undecided_dependencies(&root).expect("the manifests read"),
        [
            "crates/store/Cargo.toml: the dependency brand_new is in no layer: claim it for a layer \
          or add it to NO_LAYER, in xtask/src/layers.rs"
        ],
        "a dependency that nobody has placed"
    );
    run(&root).expect_err("and the step fails for it");
    let _ = std::fs::remove_dir_all(&root);
}

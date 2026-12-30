//! The modules of a crate are found along their declarations, and the worker names only
//! the documents and what its entry lists.

use super::super::scan::read_source;
use super::super::walk::walk_crate;
use super::super::*;
use super::broken;
use crate::files::testing::{scratch, write};

/// The modules of the crate `k` in `directory`, each with its file.
fn walked(directory: &Path) -> Result<Vec<String>> {
    let mut seen = Vec::new();
    walk_crate("k", directory, &mut |module_file| {
        let source = std::fs::read_to_string(&module_file.file)?;
        seen.push(format!(
            "{} {}",
            module_file.module.join("::"),
            crate::files::shown_path(directory, &module_file.file)
        ));
        Ok(read_source(&module_file.module, &source, &[])?.declared)
    })?;
    seen.sort();
    Ok(seen)
}

#[test]
fn the_modules_of_a_crate_are_found_along_their_declarations() {
    let root = scratch("layers-walk");
    write(
        &root,
        "lib.rs",
        "mod a; mod b; #[path = \"elsewhere.rs\"] mod d; mod e { mod f; }",
    );
    write(&root, "main.rs", "");
    write(&root, "a.rs", "mod inner;");
    write(&root, "a/inner.rs", "");
    write(&root, "b/mod.rs", "mod c;");
    write(&root, "b/c.rs", "");
    write(&root, "elsewhere.rs", "");
    write(&root, "e/f.rs", "");

    let seen = walked(&root).expect("every file is a module");
    assert_eq!(
        seen,
        [
            "k lib.rs",
            "k::a a.rs",
            "k::a::inner a/inner.rs",
            "k::b b/mod.rs",
            "k::b::c b/c.rs",
            "k::d elsewhere.rs",
            "k::e::f e/f.rs",
            "k::main main.rs",
        ]
    );

    write(&root, "b/forgotten.rs", "use fvoci_store::Store;");
    let error = walked(&root).expect_err("a file that is no module");
    assert!(
        error.to_string().contains("forgotten.rs"),
        "a file the walk does not reach is not passed over: {error}"
    );

    std::fs::remove_file(root.join("b/forgotten.rs")).expect("the file is removed");
    write(
        &root,
        "a.rs",
        "mod inner; #[path = \"elsewhere.rs\"] mod again;",
    );
    let error = walked(&root).expect_err("a file that is two modules");
    assert!(
        error.to_string().contains("declared as a module twice"),
        "a file is checked as one module, so it is one: {error}"
    );
    write(&root, "a.rs", "mod inner;");

    std::fs::remove_file(root.join("b/c.rs")).expect("the file is removed");
    let error = walked(&root).expect_err("a module without a file");
    assert!(
        error.to_string().contains("k::b::c"),
        "a declared module must have a file: {error}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The worker names the documents and its frames, and of what is in no layer only what
/// its entry lists: no file, socket, database, process or runtime.
#[test]
fn the_worker_names_only_the_documents_and_what_its_entry_lists() {
    let module = "fvoci_server::collab_worker::serve";
    assert_eq!(
        broken(
            module,
            "use std::io::{self, Read};\nuse std::collections::HashMap;\n\
             use fvoci_collab::BodyDoc;\nuse fvoci_model::Body;\n\
             fn f() { let _ = io::stdin(); std::thread::sleep(std::time::Duration::ZERO); }",
        ),
        Vec::<String>::new(),
        "what it is for"
    );
    assert_eq!(
        broken(
            module,
            "use std::net::TcpStream;\nuse std::fs;\nuse tokio::net::TcpListener;\n\
             fn f() { let _ = std::process::Command::new(\"sh\"); let _ = fs::read(\"x\"); }",
        ),
        [
            "worker>no layer std::net::TcpStream",
            "worker>no layer std::fs",
            "worker>no layer tokio::net::TcpListener",
            "worker>no layer std::process::Command::new",
            "worker>no layer std::fs::read",
        ],
        "a socket, a file, a runtime and a process"
    );
    assert_eq!(
        broken(
            module,
            "use fvoci_store::Store;\nfn f(app: &App) { app.store(); }"
        ),
        ["worker>store fvoci_store::Store", "worker>store .store()"],
        "the database"
    );
    assert_eq!(
        broken(
            "fvoci_server::app::x",
            "use std::fs;\nuse fvoci_server::collab_worker::wire::Request;"
        ),
        Vec::<String>::new(),
        "the logic names files and the worker's frames"
    );
    assert_eq!(
        broken(
            "fvoci_server::collab_worker::serve::tests",
            "use std::fs;\nfn f() { let _ = fs::read(\"x\"); }"
        ),
        Vec::<String>::new(),
        "its tests read files"
    );
    assert_eq!(
        broken(
            "fvoci_collab::scan",
            "fn f() { let _ = std::net::TcpStream::connect(\"x\"); }"
        ),
        ["collab>no layer std::net::TcpStream::connect"],
        "what the worker runs of the documents opens no socket either"
    );
}

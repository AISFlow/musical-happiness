//! The table of the layers: which crates and modules each holds, which layers it may
//! name, and what in no layer it may name; and the crates whose sources are read.

use super::Layer;

/// The layers, from the top. A request comes in through HTTP, which asks the logic,
/// which asks the store; all three speak in the types of the model.
///
/// * **http** does not call the store itself: it has no query to write and no
///   transaction to keep, and what it needs it asks of the logic.
/// * **logic** does not know HTTP: no `axum`, no request, response, header or status.
///   What it decides can be asked from a test or a task as well as from a handler.
/// * **metrics** is what HTTP and the logic count into, and knows neither of them nor
///   the store: a number of the database reaches it through the logic. Serving the
///   metrics and measuring requests are HTTP's.
/// * **collab** is the body of a card as a Y document, without input or output. Only
///   the logic and the worker ask it, and only it names `yrs`: bytes from outside are
///   read there, after its scan, and nowhere else.
/// * **webdav** is WebDAV as its RFCs write it: methods, headers and the XML of the
///   bodies, without input or output, storage or names. Of what is in no layer it names
///   only what its entry lists; which layers may ask it is for the routes that serve
///   it to decide.
/// * **worker** is the process the server starts to hold those documents, so that
///   the Y library never runs in the server's own process. It names the documents and
///   its frames on a pipe, and of the rest only what its entry lists: no file, socket,
///   database, process or runtime. The logic starts it and speaks its frames.
/// * **analyzer** is text as the lexemes of full-text search, with the Korean
///   dictionary compiled in, and only it names `lindera` and `icu_properties`. It
///   reads the dictionary once, then names no file, socket, process, thread or clock;
///   the store and the logic name it once they do, outside a write's transaction.
/// * **`pdf_text`** is the text of a PDF page by page. It reads a PDF only in a child
///   process it starts and holds to limits, and names of the rest only what its entry
///   lists: the process, its pipes and the clock, no file, socket or database. The
///   server's `main` runs the child; the logic is to ask it for text.
/// * **`pdf_reader`** is `pdf_oxide`, which reads PDFs. Only `pdf_text` may name it,
///   so that no other code reads a PDF in its own process.
/// * **`anki_collection`** is the collection of an Anki deck as bounded records. It
///   reads a collection only in a child process it starts, and the parent opens the
///   member's copy, sends it on the child's pipe and checks every record again. The
///   server's `main` runs the child; the logic asks it for a deck.
/// * **sqlite** is `rusqlite`. Only `anki_collection` may name it, so that no other
///   code reads a member's database in its own process.
/// * **confine** is how a child holds itself to its limits: the ids of its process and
///   its parent, its resource limits, its score for the out-of-memory killer, Landlock
///   and a filter of system calls, the thread the parents start their children on, and
///   the memory the parents' children take together. The readers of PDFs and of Anki
///   decks use it; it names no reader, and the server asks the readers for what it
///   needs of it. It names no file: those of the kernel it needs it asks of
///   **`kernel_files`**.
/// * **`kernel_files`** is the one module of confine that reads or writes a file
///   (`fvoci_confine::kernel`): the child's `/proc/self/oom_score_adj`, the server's
///   `/proc/self/cgroup` and the `memory.max` of its cgroups up to `/sys/fs/cgroup`,
///   and `/proc/self/exe`. Only confine asks it.
///
/// A module of the server that is not listed under another layer is HTTP: the one that
/// may do least with the data.
/// The layers whose tests alone may name another, `(layer, named)`: the tests are the
/// modules named `tests` in the layer's code. The child's tests read the collections the
/// fixtures write; the child itself names none.
const TESTS_MAY_USE: &[(&str, &str)] = &[("anki_child", "anki_fixtures")];

/// Whether the tests of `from` may name `to` ([`TESTS_MAY_USE`]).
pub(crate) fn tests_may_name(from: &Layer, to: &Layer) -> bool {
    TESTS_MAY_USE.contains(&(from.name, to.name))
}

pub(crate) const LAYERS: &[Layer] = &[
    Layer {
        name: "http",
        owns: &[
            "fvoci_server",
            "axum",
            "axum_core",
            "axum_extra",
            "http",
            "http_body",
            "http_body_util",
            "hyper",
            "hyper_util",
            "tower",
            "tower_http",
            "tower_layer",
            "tower_service",
            "utoipa_axum",
            // The dates of HTTP headers, and the parser behind axum's `Multipart`.
            "httpdate",
            "multer",
            // The HTTP types that the client of the webhooks hands on under its name.
            "reqwest::header",
            "reqwest::Method",
            "reqwest::StatusCode",
            "reqwest::Version",
        ],
        // `pdf_text`, `anki_collection`, `anki_child`: `main` runs the readers' children
        // before anything else, and says what confines them.
        may_use: &[
            "logic",
            "metrics",
            "model",
            "pdf_text",
            "anki_collection",
            "anki_child",
            "webdav",
        ],
        handles: &[],
        unlayered: None,
    },
    Layer {
        name: "logic",
        owns: &[
            "fvoci_server::app",
            // The client of the AI assistant's provider, as `search` and `webhook` are of theirs.
            "fvoci_server::ai",
            "fvoci_server::auth",
            "fvoci_server::collab",
            "fvoci_server::config",
            // The one guard of the requests to addresses that people named.
            "fvoci_server::egress",
            "fvoci_server::error",
            "fvoci_server::file_text",
            "fvoci_server::geo",
            "fvoci_server::permissions",
            "fvoci_server::realtime",
            "fvoci_server::scheduler",
            "fvoci_server::search",
            "fvoci_server::storage",
            "fvoci_server::webhook",
            "csv",
            "csv_core",
            "encoding_rs",
            "lettre",
            "mail_builder",
            "pulldown_cmark",
        ],
        may_use: &[
            "metrics",
            "collab",
            "worker",
            "store",
            "model",
            "webdav",
            "analyzer",
            "pdf_text",
            "anki_collection",
            // The tests' collections, written with SQLite: `test-util` only.
            "anki_fixtures",
        ],
        handles: &[],
        unlayered: None,
    },
    Layer {
        name: "worker",
        owns: &["fvoci_server::collab_worker"],
        may_use: &["collab", "model"],
        handles: &[],
        unlayered: Some(&[
            "std::collections",
            "std::env::args_os",
            "std::io",
            "std::thread::sleep",
            "std::time::Duration",
            "serde_json",
            "thiserror",
        ]),
    },
    Layer {
        name: "collab",
        owns: &["fvoci_collab", "yrs"],
        may_use: &["model"],
        handles: &[],
        // What the worker runs: no file, socket, process, thread or runtime here either.
        unlayered: Some(&[
            "std::collections",
            "std::fmt",
            "std::hash::Hash",
            "std::io::Result",
            "std::io::Write",
            "std::mem::replace",
            "std::mem::take",
            "std::sync::Arc",
            "serde_json",
            "thiserror",
        ]),
    },
    Layer {
        name: "webdav",
        owns: &["fvoci_webdav"],
        may_use: &["model"],
        handles: &[],
        // Bytes in, bytes out: no file, socket, process, thread or runtime of std. The
        // writer's `io::Write` is a sink in memory, which `quick-xml` writes into.
        unlayered: Some(&[
            "std::borrow::Cow",
            "std::collections::BTreeMap",
            "std::collections::BTreeSet",
            "std::fmt",
            "std::io::Error",
            "std::io::ErrorKind",
            "std::io::Write",
            "std::iter::once",
            "std::mem::replace",
            "std::str::FromStr",
            "std::str::from_utf8",
            "std::sync::Arc",
            "std::sync::LazyLock",
            "std::time::Duration",
            "jiff",
            "percent_encoding",
            "quick_xml",
            "thiserror",
        ]),
    },
    Layer {
        name: "pdf_text",
        owns: &["fvoci_pdf_text"],
        may_use: &["pdf_reader", "confine"],
        handles: &[],
        // The parent starts the child and speaks to it through pipes under a clock; the
        // child reads its standard input and writes its standard output. Neither opens a
        // file or a socket. How the child confines itself, and the thread its children
        // are started on, are `confine`'s. The acts the tests' probe tries on files and
        // sockets are in the tests' executable, not here.
        unlayered: Some(&[
            "std::env::args_os",
            "std::ffi::OsString",
            "std::fmt",
            "std::io",
            "std::num::NonZeroU32",
            "std::num::NonZeroU64",
            "std::num::NonZeroUsize",
            "std::path::PathBuf",
            "std::process::ExitStatus",
            "std::process::id",
            "std::process::Stdio",
            "std::str::Chars",
            "std::str::from_utf8",
            "std::sync::Arc",
            "std::sync::atomic",
            "std::thread::available_parallelism",
            "std::thread::scope",
            "std::thread::spawn",
            "std::time::Duration",
            "std::time::Instant",
            "rustix::process::Signal::Kill",
            "rustix::process::parent_process_death_signal",
            "rustix::system::sysinfo",
            "thiserror",
            "tokio::io",
            "tokio::process",
            "tokio::sync::OwnedSemaphorePermit",
            "tokio::sync::Semaphore",
            "tokio::time::timeout",
            "tokio::try_join",
            "tracing",
            "unicode_normalization",
        ]),
    },
    Layer {
        name: "anki_collection",
        owns: &["fvoci_anki_collection"],
        may_use: &["anki_child", "confine", "model"],
        handles: &[],
        // The parent opens the member's copy of a collection, starts the child and
        // speaks to it through pipes under a clock. It names no SQLite: what it knows of
        // the child is the child's arguments and, for the tests, its answer read in this
        // process. How the child confines itself, and the thread its children are
        // started on, are `confine`'s.
        unlayered: Some(&[
            "std::collections::HashMap",
            "std::collections::HashSet",
            "std::ffi::OsString",
            "std::fmt",
            "std::io",
            "std::iter::repeat_n",
            "std::mem::replace",
            "std::mem::take",
            "std::num::NonZeroU32",
            "std::num::NonZeroU64",
            "std::num::NonZeroUsize",
            "std::path::Path",
            "std::path::PathBuf",
            "std::process::ExitStatus",
            "std::process::Stdio",
            "std::process::id",
            "std::str::from_utf8",
            "std::sync::Arc",
            "std::time::Duration",
            "std::time::Instant",
            "thiserror",
            "tokio::fs::File",
            "tokio::io",
            "tokio::process",
            "tokio::sync::Semaphore",
            "tokio::task::spawn_blocking",
            "tokio::time::timeout_at",
            "tokio::try_join",
            "tracing",
        ]),
    },
    // The only code of the workspace that names SQLite: the child, which reads a member's
    // collection in a process of its own, and the tests' writer of collections. The
    // parent, and so the server, opens no connection.
    Layer {
        name: "anki_child",
        owns: &["fvoci_anki_collection::child"],
        may_use: &["sqlite", "confine", "model", "anki_collection"],
        handles: &[],
        // The child reads the copy from its standard input into SQLite's memory and
        // writes records to its standard output. It names no file and no socket.
        unlayered: Some(&[
            "std::collections::HashMap",
            "std::collections::HashSet",
            "std::env::args_os",
            "std::io",
            "std::ptr::NonNull",
            "std::time::Instant",
            "serde::Deserialize",
            "serde_json::from_str",
            "thiserror",
        ]),
    },
    Layer {
        name: "anki_fixtures",
        owns: &["fvoci_anki_collection::fixtures"],
        may_use: &["sqlite", "anki_collection"],
        handles: &[],
        unlayered: Some(&[]),
    },
    Layer {
        name: "sqlite",
        owns: &["rusqlite"],
        may_use: &[],
        handles: &[],
        // No code of the workspace is in it: the crate is named, not read.
        unlayered: Some(&[]),
    },
    Layer {
        name: "confine",
        owns: &["fvoci_confine"],
        may_use: &["kernel_files"],
        handles: &[],
        // A child sets its own limits (`libc`, `rustix`), its ids, its score for the
        // out-of-memory killer, Landlock and a filter of system calls; the parents start
        // their children on a thread of its own, on a runtime of one thread, and reserve
        // each child's memory from a budget. No socket, database or file: the kernel's
        // files it needs are `kernel_files`'.
        unlayered: Some(&[
            "std::error::Error",
            "std::fmt",
            "std::io",
            "std::num::NonZeroU32",
            "std::num::NonZeroU64",
            "std::os::unix::process::ExitStatusExt",
            "std::os::unix::process::parent_id",
            "std::panic::resume_unwind",
            // What `this_executable` returns; the path is `kernel_files`'.
            "std::path::PathBuf",
            "std::process::ExitStatus",
            "std::process::id",
            "std::sync::Arc",
            "std::sync::mpsc::sync_channel",
            "std::thread::Builder",
            "std::time::Instant",
            "landlock",
            "libc",
            "rustix::process::Resource",
            "rustix::process::Rlimit",
            "rustix::process::Signal::Kill",
            "rustix::process::getrlimit",
            "rustix::process::set_parent_process_death_signal",
            "rustix::process::setrlimit",
            "rustix::system::sysinfo",
            "rustix::thread::set_no_new_privs",
            "seccompiler::apply_filter",
            "seccompiler::sock_filter",
            "thiserror",
            "tokio::runtime::Builder",
            "tokio::runtime::Handle",
            "tokio::sync::OwnedSemaphorePermit",
            "tokio::sync::Semaphore",
            "tokio::sync::oneshot",
            "tokio::task::JoinHandle",
            "tokio::time::timeout_at",
            "tracing",
        ]),
    },
    Layer {
        name: "kernel_files",
        owns: &["fvoci_confine::kernel"],
        may_use: &[],
        handles: &[],
        // The only code of confine that reads or writes a file, and only these two
        // calls: no `File`, directory or other call of `std::fs`. Its places are the
        // module's constants, and the cgroups' paths it builds from `/sys/fs/cgroup`
        // and the plain names the kernel gave.
        unlayered: Some(&[
            "std::env::current_exe",
            "std::fs::read_to_string",
            "std::fs::write",
            "std::io",
            "std::path::Path",
            "std::path::PathBuf",
        ]),
    },
    Layer {
        name: "pdf_reader",
        owns: &["pdf_oxide"],
        may_use: &[],
        handles: &[],
        // No code of the workspace is in it: the crate is named, not read.
        unlayered: Some(&[]),
    },
    Layer {
        name: "metrics",
        owns: &["fvoci_server::metrics", "prometheus"],
        may_use: &[],
        handles: &[],
        unlayered: None,
    },
    Layer {
        name: "store",
        owns: &["fvoci_store"],
        may_use: &["model", "analyzer"],
        handles: &["store"],
        unlayered: None,
    },
    Layer {
        name: "analyzer",
        owns: &["fvoci_analyzer", "lindera", "icu_properties"],
        may_use: &[],
        handles: &[],
        // Archive read in memory (`Cursor`/`Read`); `Cell` is `test-util` step counting.
        unlayered: Some(&[
            "std::borrow::Cow",
            "std::cell::Cell",
            "std::collections::HashSet",
            "std::fmt",
            "std::io::Cursor",
            "std::io::Error",
            "std::io::Read",
            "std::ops::Range",
            "std::sync::Arc",
            "std::sync::LazyLock",
            "thiserror",
            "unicode_normalization",
            "zip",
        ]),
    },
    Layer {
        name: "ocr_lane",
        owns: &["fvoci_ocr_lane", "ort", "image"],
        // Standalone HTTP binary using axum/http; does not depend on `fvoci-server`.
        may_use: &["http"],
        handles: &[],
        unlayered: None,
    },
    Layer {
        name: "model",
        owns: &["fvoci_model"],
        may_use: &[],
        handles: &[],
        unlayered: None,
    },
];

/// The crates whose sources are read: the name paths are written with, and the
/// directory of the sources. Tests outside `src` are not read: they drive the server
/// from outside and prepare what they need in the store.
pub(crate) const CRATES: &[(&str, &str)] = &[
    ("fvoci_server", "crates/server/src"),
    ("fvoci_store", "crates/store/src"),
    ("fvoci_collab", "crates/collab/src"),
    ("fvoci_webdav", "crates/webdav/src"),
    ("fvoci_model", "crates/model/src"),
    ("fvoci_analyzer", "crates/analyzer/src"),
    ("fvoci_pdf_text", "crates/pdf-text/src"),
    ("fvoci_anki_collection", "crates/anki-collection/src"),
    ("fvoci_confine", "crates/confine/src"),
    ("fvoci_ocr_lane", "crates/ocr-lane/src"),
];

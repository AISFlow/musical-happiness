//! `cargo xtask check`, the step "layers": which code may name which.
//!
//! The layers are defined in one place, [`LAYERS`]. Code of a layer names its own layer,
//! the layers its entry lists, and everything that is in no layer (the standard library,
//! `tokio`, `serde`). The step reads the sources of [`CRATES`]; what it sees and what it
//! cannot see is said at [`scan::read_source`].
//!
//! Every use that breaks the rule fails the step; there is no list of uses let pass.

pub(crate) mod scan;
pub(crate) mod walk;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context as _, Result, bail};

use crate::files;
use crate::steps;
use scan::{Declared, Reference, Target};
use walk::ModuleFile;

/// A layer: the code that belongs to it and the layers that code may name.
#[derive(Debug)]
pub(crate) struct Layer {
    name: &'static str,
    /// What the layer is made of: crates (`axum`) and modules of the crates of this
    /// workspace (`fvoci_server::app`), with everything under them. Where two layers
    /// claim a path, the longer claim wins: `fvoci_server::app` is logic although
    /// `fvoci_server` is HTTP.
    owns: &'static [&'static str],
    /// The other layers its code may name.
    may_use: &'static [&'static str],
    /// The accessors and fields through which other code holds this layer: `.store()`
    /// and `.store` are the database, whatever the type is called where they are used.
    handles: &'static [&'static str],
    /// What the layer may name of what is in no layer (the standard library and
    /// [`NO_LAYER`]): `None` for all of it, else only these paths and what is under
    /// them. A module `tests` names what it needs.
    unlayered: Option<&'static [&'static str]>,
}

impl Layer {
    /// Whether code of this layer may name `other`.
    fn may_name(&self, other: &Layer) -> bool {
        self.name == other.name || self.may_use.contains(&other.name)
    }
}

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
///
/// A module of the server that is not listed under another layer is HTTP: the one that
/// may do least with the data.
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
            // The dates of HTTP headers.
            "httpdate",
            // The HTTP types that the client of the webhooks hands on under its name.
            "reqwest::header",
            "reqwest::Method",
            "reqwest::StatusCode",
            "reqwest::Version",
        ],
        // `pdf_text`: `main` runs the child of the PDF reader before anything else.
        may_use: &["logic", "metrics", "model", "pdf_text"],
        handles: &[],
        unlayered: None,
    },
    Layer {
        name: "logic",
        owns: &[
            "fvoci_server::app",
            // The client of the AI assistant's provider, as `search` and `webhook` are
            // of theirs.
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
            "encoding_rs",
            "lettre",
            "mail_builder",
            "pulldown_cmark",
        ],
        may_use: &["metrics", "collab", "worker", "store", "model"],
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
        may_use: &["pdf_reader"],
        handles: &[],
        // The parent starts the child and speaks to it through pipes under a clock; the
        // child reads its standard input, writes its standard output and sets its own
        // limits (`libc`, `rustix`). Neither opens a file or a socket. The parent names
        // the server's own executable, which it starts as the child, holds how many
        // children run at once (a semaphore, the host's cores and memory), and starts
        // them on a thread of its own, on a runtime of one thread. The child confines
        // itself by the ids of its process and its parent, Landlock and a filter of
        // system calls. The acts the tests' probe tries on files and sockets are in the
        // tests' executable, not here.
        unlayered: Some(&[
            "std::env::args_os",
            "std::env::current_exe",
            "std::ffi::OsString",
            "std::fmt",
            "std::io",
            "std::num::NonZeroU32",
            "std::num::NonZeroU64",
            "std::num::NonZeroUsize",
            "std::os::unix::process::ExitStatusExt",
            "std::os::unix::process::parent_id",
            "std::panic::resume_unwind",
            "std::path::Path",
            "std::path::PathBuf",
            "std::process::ExitStatus",
            "std::process::id",
            "std::process::Stdio",
            "std::str::Chars",
            "std::str::from_utf8",
            "std::sync::Arc",
            "std::sync::atomic",
            "std::sync::mpsc::sync_channel",
            "std::thread::Builder",
            "std::thread::available_parallelism",
            "std::time::Duration",
            "landlock",
            "libc",
            "rustix::process::Resource",
            "rustix::process::Rlimit",
            "rustix::process::Signal::Kill",
            "rustix::process::getrlimit",
            "rustix::process::parent_process_death_signal",
            "rustix::process::set_parent_process_death_signal",
            "rustix::process::setrlimit",
            "rustix::system::sysinfo",
            "rustix::thread::set_no_new_privs",
            "seccompiler::apply_filter",
            "seccompiler::sock_filter",
            "thiserror",
            "tokio::io",
            "tokio::process",
            "tokio::runtime::Builder",
            "tokio::runtime::Handle",
            "tokio::sync::OwnedSemaphorePermit",
            "tokio::sync::Semaphore",
            "tokio::sync::oneshot",
            "tokio::task::JoinHandle",
            "tokio::try_join",
            "tokio::time::timeout",
            "tracing",
            "unicode_normalization",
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
        may_use: &["model"],
        handles: &["store"],
        unlayered: None,
    },
    Layer {
        name: "analyzer",
        owns: &["fvoci_analyzer", "lindera", "icu_properties"],
        may_use: &[],
        handles: &[],
        // The archive of the dictionary is read from memory (`Cursor`, `Read`).
        unlayered: Some(&[
            "std::borrow::Cow",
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
        name: "model",
        owns: &["fvoci_model", "idna"],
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
];

/// The crates the code of [`CRATES`] depends on that are in no layer: any layer may
/// name them. A dependency that is neither here nor claimed by a layer fails the step,
/// so that taking one on is a decision about who may name it. (`reqwest` is here for
/// its client; the HTTP types it hands on are claimed by the HTTP layer.)
pub(crate) const NO_LAYER: &[&str] = &[
    "anyhow",
    "argon2",
    "aws_lc_rs",
    "base64",
    "bytes",
    "clap",
    "flate2",
    "form_urlencoded",
    "futures_util",
    "getrandom",
    "jiff",
    "libc",
    "jsonwebtoken",
    "landlock",
    "md_5",
    "object_store",
    "percent_encoding",
    "quick_xml",
    "reqwest",
    "rustix",
    "rustls_webpki",
    "seccompiler",
    "serde",
    "serde_json",
    "sha2",
    "sqlx",
    "subtle",
    "thiserror",
    "tokio",
    "tokio_rustls",
    "tokio_util",
    "tracing",
    "tracing_subscriber",
    "unicode_normalization",
    "unicode_properties",
    "unicode_segmentation",
    "utoipa",
    "uuid",
    "zip",
];

/// The crates of the language, which are in no layer.
const UNLAYERED_ROOTS: [&str; 3] = ["std", "core", "alloc"];

/// What a use of something in no layer that a layer may not name is said to name.
const NO_LAYER_NAME: &str = "no layer";

/// Code of one layer that names another layer it may not name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    /// The file, from the workspace root, with `/`.
    file: String,
    line: usize,
    from: &'static str,
    to: &'static str,
    /// What is named: a path (`fvoci_store::Store`) or a handle (`.store().get_block`).
    named: String,
}

/// The step: reads the sources and says each use that breaks the rule.
///
/// # Errors
///
/// Fails if a source cannot be read, or if any use breaks the rule.
pub(crate) fn run(root: &Path) -> Result<()> {
    let sources = Sources::read(root)?;
    let mut problems = undecided_dependencies(root)?;
    problems.extend(sources.stale_layers());
    problems.extend(sources.refused());
    problems.extend(judge(&sources.violations()));
    if problems.is_empty() {
        steps::say("    no layer names another against the rule");
        return Ok(());
    }
    for problem in &problems {
        steps::say(&format!("    {problem}"));
    }
    steps::say(
        "    what is named goes to a layer that may name it, or the layer asks one that may \
         name it for what it needs",
    );
    bail!("{} uses break the rule of the layers", problems.len())
}

/// What the sources of the workspace name.
#[derive(Debug, Default)]
struct Sources {
    /// Each file, as the messages write it, with what it names.
    files: Vec<(String, Vec<Reference>)>,
    /// The modules that were read, those written inside a file included.
    modules: BTreeSet<String>,
    /// The names that are a module in one place and may be something else in another:
    /// a module declared under a condition (`#[cfg(…)]`) or inside the body of a
    /// function, and a name given inside the body of a function.
    unsettled: BTreeSet<String>,
    /// The names given to paths, in any module: who names the key names the values.
    aliases: BTreeMap<String, Vec<String>>,
    /// The modules that import everything of a path (`use path::*`): who names
    /// something in the key may be naming it in one of the values.
    globs: BTreeMap<String, Vec<String>>,
}

impl Sources {
    /// Reads the sources of [`CRATES`] below `root`.
    fn read(root: &Path) -> Result<Self> {
        let mut sources = Self::default();
        for (name, directory) in CRATES {
            walk::walk_crate(name, &root.join(directory), &mut |module_file| {
                let ModuleFile { module, file } = module_file;
                let source = std::fs::read_to_string(file)
                    .with_context(|| format!("reading {}", file.display()))?;
                let shown = files::shown_path(root, file);
                sources
                    .add(&shown, module, &source)
                    .with_context(|| format!("reading {shown}"))
            })?;
        }
        sources.files.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(sources)
    }

    /// Adds the file `file`, which is the module `module`, and answers the modules it
    /// declares.
    fn add(&mut self, file: &str, module: &[String], source: &str) -> Result<Vec<Declared>> {
        let handles: Vec<&str> = LAYERS
            .iter()
            .flat_map(|layer| layer.handles.iter().copied())
            .collect();
        let read = scan::read_source(module, source, &handles)?;
        self.modules.extend(read.modules);
        self.unsettled.extend(read.conditional);
        for alias in read.aliases {
            if alias.in_body {
                self.unsettled.insert(alias.name.clone());
            }
            self.aliases
                .entry(alias.name)
                .or_default()
                .push(alias.target);
        }
        for reference in &read.references {
            if let Target::Path { path, .. } = &reference.target
                && let Some(everything_of) = path.strip_suffix("::*")
            {
                self.globs
                    .entry(reference.module.clone())
                    .or_default()
                    .push(everything_of.to_owned());
            }
        }
        self.files.push((file.to_owned(), read.references));
        Ok(read.declared)
    }

    /// Everything a path may stand for: itself, and what the names on its way were
    /// given to. A re-export, a renamed import and a type alias lead on from here.
    /// At most [`MOST_FORMS`]: that many means names given in a circle.
    ///
    /// A name that has names after it is a module where there is one, whatever else
    /// was given that name: after `mod download; pub use download::download;` the
    /// function is `download` alone, and `download::Slot` is the module's. A module
    /// likewise comes before what an import of everything brought under its name.
    /// The name alone is read both ways, also where it can only be the module
    /// (`use app::download::{self}`).
    fn reached(&self, path: &str) -> Vec<String> {
        let mut reached = vec![path.to_owned()];
        let mut at = 0;
        while let Some(current) = reached.get(at).cloned()
            && reached.len() < MOST_FORMS
        {
            at += 1;
            let ends: Vec<usize> = current
                .match_indices("::")
                .map(|(end, _)| end)
                .chain([current.len()])
                .collect();
            let mut next = Vec::new();
            // What a name was given to comes before what an import of everything may
            // have brought: the first is known, the second is a guess that only counts
            // where it leads on to a given name or to another layer.
            for end in &ends {
                let (prefix, rest) = current.split_at(*end);
                if !rest.is_empty() && self.is_module_everywhere(prefix) {
                    continue;
                }
                let named = self.aliases.get(prefix).into_iter().flatten();
                next.extend(named.map(|target| format!("{target}{rest}")));
            }
            for end in &ends {
                let (prefix, rest) = current.split_at(*end);
                let Some(names) = rest.strip_prefix("::") else {
                    continue;
                };
                let first = names.split("::").next().unwrap_or(names);
                if self.is_module_everywhere(&format!("{prefix}::{first}")) {
                    continue;
                }
                let held = self.globs.get(prefix).into_iter().flatten();
                next.extend(held.map(|target| format!("{target}{rest}")));
            }
            for form in next {
                if !reached.contains(&form) && reached.len() < MOST_FORMS {
                    reached.push(form);
                }
            }
        }
        reached
    }

    /// Whether `path` is a module wherever it is written, so that nothing else can
    /// have its name before `::`: the language lets a module share its name with a
    /// function or a constant, and with nothing a path can lead through. Not so where
    /// the module, or a module around it, is there under a condition only, or where
    /// the name is given again inside the body of a function.
    fn is_module_everywhere(&self, path: &str) -> bool {
        self.modules.contains(path) && !self.unsettled.iter().any(|name| is_within(path, name))
    }

    /// Every way to read the path of a reference: as written, and, where its first
    /// name is none the file knows, as a name that an import of everything brought
    /// into the module. One name alone that the file does not know is a local, unless
    /// such an import brought it.
    fn readings(&self, reference: &Reference) -> Vec<String> {
        let Target::Path { path, open } = &reference.target else {
            return Vec::new();
        };
        let mut readings = Vec::new();
        if !open || path.contains("::") {
            readings.push(path.clone());
        }
        if *open {
            // Everything of another layer is refused as such; its names are not guessed.
            let own = layer_of(&reference.module).map(|layer| layer.name);
            let everything_of = self
                .globs
                .get(&reference.module)
                .into_iter()
                .flatten()
                .filter(|target| layer_of(target).is_none_or(|layer| Some(layer.name) == own));
            readings.extend(everything_of.map(|target| format!("{target}::{path}")));
        }
        readings
    }

    /// The layer `from` may not name and `path` leads to, with the path as it is there.
    fn broken_by(&self, from: &Layer, path: &str) -> Option<(&'static Layer, String)> {
        self.reached(path).into_iter().find_map(|form| {
            let to = layer_of(&form)?;
            (!from.may_name(to)).then_some((to, form))
        })
    }

    /// What is in no layer that `from` may not name and `path` leads to, with the path
    /// as it is there: for a layer that names only what its entry lists of it.
    fn unlisted_by(&self, from: &Layer, path: &str) -> Option<(&'static str, String)> {
        let listed = from.unlayered?;
        self.reached(path)
            .into_iter()
            .find(|form| {
                let root = form.split("::").next().unwrap_or(form);
                let unlayered = UNLAYERED_ROOTS.contains(&root) || NO_LAYER.contains(&root);
                unlayered
                    && layer_of(form).is_none()
                    && !listed.iter().any(|allowed| is_within(form, allowed))
            })
            .map(|form| (NO_LAYER_NAME, form))
    }

    /// Every use that breaks the rule.
    fn violations(&self) -> Vec<Violation> {
        let mut violations = Vec::new();
        for (file, references) in &self.files {
            for reference in references {
                let Some(from) = layer_of(&reference.module) else {
                    continue;
                };
                let broken = match &reference.target {
                    Target::Path { path, .. } => {
                        let readings = self.readings(reference);
                        readings
                            .iter()
                            .find_map(|reading| self.broken_by(from, reading))
                            .or_else(|| handle_by_path(from, path))
                            .map(|(to, named)| (to.name, named))
                            .or_else(|| {
                                // A module of tests is not run by what the list is for.
                                let in_tests =
                                    reference.module.split("::").any(|name| name == "tests");
                                readings
                                    .iter()
                                    .filter(|_| !in_tests)
                                    .find_map(|reading| self.unlisted_by(from, reading))
                            })
                    }
                    Target::Handle { name, written } => {
                        handle_layer(from, name).map(|to| (to.name, written.clone()))
                    }
                    Target::Included => None,
                };
                if let Some((to, named)) = broken {
                    violations.push(Violation {
                        file: file.clone(),
                        line: reference.line,
                        from: from.name,
                        to,
                        named,
                    });
                }
            }
        }
        violations
    }

    /// What is refused, listed or not, because the reading cannot follow it: an import
    /// of everything of another layer (`use fvoci_store::*`), `include!`, and names
    /// given in a circle.
    fn refused(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (file, references) in &self.files {
            for reference in references {
                let place = format!("{file}:{}", reference.line);
                let path = match &reference.target {
                    Target::Path { path, .. } => path,
                    Target::Handle { .. } => continue,
                    Target::Included => {
                        problems.push(format!(
                            "{place}: include! brings in code that is not read. Make it a module"
                        ));
                        continue;
                    }
                };
                let layers = (layer_of(&reference.module), layer_of(path));
                if let (Some(from), Some(to)) = layers
                    && path.ends_with("::*")
                    && from.name != to.name
                {
                    problems.push(format!(
                        "{place}: {} imports everything of {}: {path}. Name what is imported",
                        from.name, to.name
                    ));
                }
                for reading in self.readings(reference) {
                    if self.reached(&reading).len() >= MOST_FORMS {
                        problems.push(format!(
                            "{place}: {reading} leads through names that are given in a circle"
                        ));
                    }
                }
            }
        }
        problems
    }

    /// The entries of [`LAYERS`] that name a module of a read crate which is not
    /// there: a module that was renamed would otherwise become HTTP without a word.
    fn stale_layers(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for layer in LAYERS {
            for owned in layer.owns {
                let of_a_read_crate = CRATES
                    .iter()
                    .any(|(name, _)| owned.starts_with(&format!("{name}::")));
                if of_a_read_crate && !self.modules.contains(*owned) {
                    problems.push(format!(
                        "{owned} is listed as {} and is no module: correct the table in \
                         xtask/src/layers.rs",
                        layer.name
                    ));
                }
            }
        }
        problems
    }
}

/// The dependencies of the crates of [`CRATES`] that nobody has placed: neither claimed
/// by a layer nor in [`NO_LAYER`]. Dependencies of the tests alone are not looked at.
fn undecided_dependencies(root: &Path) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for (_, directory) in CRATES {
        let manifest = Path::new(directory).with_file_name("Cargo.toml");
        let text = std::fs::read_to_string(root.join(&manifest))
            .with_context(|| format!("reading {}", manifest.display()))?;
        for name in dependencies(&text) {
            if layer_of(&name).is_none() && !NO_LAYER.contains(&name.as_str()) {
                problems.push(format!(
                    "{}: the dependency {name} is in no layer: claim it for a layer or add it \
                     to NO_LAYER, in xtask/src/layers.rs",
                    files::shown_path(root, &root.join(&manifest))
                ));
            }
        }
    }
    Ok(problems)
}

/// The names of a manifest's dependencies, as paths write them (`tower_http`): those
/// under `[dependencies]` and under `[target.'cfg(…)'.dependencies]`, and each with a
/// table of its own (`[dependencies.tokio]`). Those of the tests and the build are not.
fn dependencies(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut listing = false;
    for line in manifest.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            let table = Table::of(header.trim_end_matches(']').trim());
            listing = table == Table::Dependencies;
            if let Table::Dependency(name) = table {
                names.push(name);
            }
        } else if listing && line.starts_with(|first: char| first.is_ascii_alphanumeric()) {
            // A dependency's line, not a comment or a line of a list it spreads over.
            names.extend(line.split(['=', '.', ' ']).next());
        }
    }
    names
        .into_iter()
        .map(|name| name.replace('-', "_"))
        .collect()
}

/// A table of a manifest, as [`dependencies`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Table<'manifest> {
    /// The crate's dependencies, for every platform or one.
    Dependencies,
    /// One of them, with a table of its own.
    Dependency(&'manifest str),
    /// Anything else, those of the tests and the build among them.
    Other,
}

impl<'manifest> Table<'manifest> {
    /// The table whose header is `header`, without its brackets.
    fn of(header: &'manifest str) -> Self {
        let table = match header.strip_prefix("target.") {
            // A platform's `cfg(…)`, then `.dependencies` and perhaps a dependency's name.
            Some(platform) => match platform.find(".dependencies") {
                Some(at) => &platform[at + 1..],
                None => return Self::Other,
            },
            None => header,
        };
        match table.strip_prefix("dependencies") {
            Some("") => Self::Dependencies,
            Some(name) => name.strip_prefix('.').map_or(Self::Other, Self::Dependency),
            None => Self::Other,
        }
    }
}

/// The layer whose handle `name` is, if `from` may not name that layer.
fn handle_layer(from: &Layer, name: &str) -> Option<&'static Layer> {
    LAYERS
        .iter()
        .find(|layer| layer.handles.contains(&name))
        .filter(|to| !from.may_name(to))
}

/// A handle that is taken by the path of its accessor instead of a call on a value:
/// `App::store(&app)`, `.map(App::store)`.
fn handle_by_path(from: &Layer, path: &str) -> Option<(&'static Layer, String)> {
    let mut names = path.rsplit("::");
    let (accessor, owner) = (names.next()?, names.next()?);
    handle_layer(from, accessor).map(|to| (to, format!("{owner}::{accessor}")))
}

/// How many forms of one path are followed: more than any real chain of names, and an
/// end for names that are given in a circle.
const MOST_FORMS: usize = 64;

/// Whether `path` is `around` or something inside it: a prefix that ends at a whole name.
fn is_within(path: &str, around: &str) -> bool {
    path.strip_prefix(around)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
}

/// The layer a path belongs to: the one with the longest claim on it.
fn layer_of(path: &str) -> Option<&'static Layer> {
    LAYERS
        .iter()
        .flat_map(|layer| layer.owns.iter().map(move |owned| (layer, *owned)))
        .filter(|(_, owned)| is_within(path, owned))
        .max_by_key(|(_, owned)| owned.len())
        .map(|(layer, _)| layer)
}

/// Says each use that breaks the rule, once for every file and what it names, with
/// the lines it is named on.
fn judge(violations: &[Violation]) -> Vec<String> {
    let mut found: BTreeMap<(&str, &str), Vec<&Violation>> = BTreeMap::new();
    for violation in violations {
        found
            .entry((violation.file.as_str(), violation.named.as_str()))
            .or_default()
            .push(violation);
    }
    found
        .into_iter()
        .filter_map(|((file, named), uses)| {
            let first = uses.first()?;
            let lines: Vec<String> = uses.iter().map(|used| used.line.to_string()).collect();
            Some(format!(
                "{file}:{}: {} names {}: {named}",
                lines.join(","),
                first.from,
                first.to,
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;

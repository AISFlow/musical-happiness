//! `cargo xtask check`, in the step "layers": the migrations of the schema and the list
//! that applies them.
//!
//! The server applies the files that `STEPS` (`crates/store/src/schema/steps.rs`)
//! includes, and only those: a `.sql` file in `crates/store/schema/postgres/` that the
//! list does not name is never applied, and nothing else says so. The guard holds the
//! two together: every file of the directory is included once, every included file is
//! there, and the files are numbered `0001_`, `0002_`, … in the order of the list, as
//! its `version`s are.
//!
//! sqlx runs each file in one transaction, forward only. So a file holds no statement
//! that controls the transaction ([`TRANSACTION_CONTROL`]) or cannot run inside one
//! ([`OUTSIDE_A_TRANSACTION`]): `CREATE INDEX CONCURRENTLY` fails there, and a `COMMIT`
//! between batches would leave half a migration applied and recorded as none.
//! `REFRESH MATERIALIZED VIEW CONCURRENTLY` runs inside one and passes.

mod sql;

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};
use syn::spanned::Spanned as _;

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};

pub(crate) const GUARD: Guard = Guard {
    name: "migrations and STEPS",
    switch: Switch::On,
    fix: "before launch fold the change into 0001_baseline.sql; after it, add the file to \
          STEPS in crates/store/src/schema/steps.rs, numbered after the last; a statement \
          that controls the transaction or cannot run in one (COMMIT, BEGIN, SAVEPOINT, \
          CONCURRENTLY) is dropped or becomes an operator's step outside the migrations",
};

/// The directory of the migrations, the file that lists them, and the canonical relative
/// prefix `include_str!` uses from that file.
const DIRECTORY: &str = "crates/store/schema/postgres";
const LIST: &str = "crates/store/src/schema/steps.rs";
const INCLUDE_PREFIX: &str = "../../schema/postgres/";

const TRANSACTION_CONTROL: [&[&str]; 9] = [
    &["begin"],
    &["start", "transaction"],
    &["commit"],
    &["end"],
    &["rollback"],
    &["abort"],
    &["savepoint"],
    &["release"],
    &["prepare", "transaction"],
];

const OUTSIDE_A_TRANSACTION: [&[&str]; 5] = [
    &["create", "index"],
    &["create", "unique", "index"],
    &["drop", "index"],
    &["reindex"],
    &["alter", "table"],
];

const CONCURRENTLY: &str = "concurrently";

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if the directory or the list cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    places_in(workspace.root())
}

/// The guard's places under `root`, rejecting symlinks inside [`DIRECTORY`].
fn places_in(root: &Path) -> Result<Found> {
    let list = fs::read_to_string(root.join(LIST)).with_context(|| format!("reading {LIST}"))?;
    let is_symlink = |p: &Path, label: &str| -> Result<bool> {
        let meta = fs::symlink_metadata(p).with_context(|| format!("reading {label}"))?;
        Ok(meta.file_type().is_symlink())
    };
    let dir = root.join(DIRECTORY);
    if is_symlink(&dir, DIRECTORY)? {
        let p = Place::new(DIRECTORY, 1, "migrations directory may not be a symlink");
        return Ok(("0 migrations".to_owned(), vec![p]));
    }
    let (mut files, mut places) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {DIRECTORY}"))? {
        let entry = entry.with_context(|| format!("reading {DIRECTORY}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = format!("{DIRECTORY}/{name}");
        if is_symlink(&entry.path(), &rel)? {
            let msg = "migrations directory may not contain symlinks";
            places.push(Place::new(&rel, 1, msg));
            continue;
        }
        if Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
        {
            files.push(name);
        }
    }
    places.extend(find(&files, &list));
    for file in &files {
        let path = format!("{DIRECTORY}/{file}");
        let text =
            fs::read_to_string(root.join(&path)).with_context(|| format!("reading {path}"))?;
        places.extend(transaction_places(&path, &text));
    }
    Ok((format!("{} migrations", files.len()), places))
}

/// Statements controlling the transaction ([`TRANSACTION_CONTROL`]) or forbidden inside one
/// ([`OUTSIDE_A_TRANSACTION`] with `CONCURRENTLY`), after blanking comments and bodies.
pub(crate) fn transaction_places(path: &str, text: &str) -> Vec<Place> {
    let code = sql::code_of(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut places = Vec::new();
    for (line, statement) in sql::statements(&code) {
        let words = sql::words(statement);
        let leads = |p: &[&str]| words.len() >= p.len() && words.iter().zip(p).all(|(w, q)| w == q);
        let has = |q: &str| words.iter().any(|w| w == q);
        let controls = TRANSACTION_CONTROL.iter().any(|p| leads(p));
        let outside = has(CONCURRENTLY)
            && OUTSIDE_A_TRANSACTION.iter().any(|p| leads(p))
            && (!leads(&["alter", "table"]) || has("detach"));
        if controls || outside {
            let shown = lines.get(line - 1).map_or("", |s| s.trim());
            let msg = format!("`{shown}` cannot run in the one transaction of a migration");
            places.push(Place::new(path, line, msg));
        }
    }
    places
}

/// The places where the files of the directory and the `STEPS` AST disagree.
pub(crate) fn find(files: &[String], list: &str) -> Vec<Place> {
    let elements = match steps_elements(list) {
        Ok(elements) => elements,
        Err(place) => return vec![place],
    };
    let mut places = Vec::new();
    let mut included = Vec::new();
    for (position, expr) in elements.iter().enumerate() {
        if let Some(name) = check_step(position + 1, expr, files, &mut places) {
            included.push(name);
        }
    }
    for file in files {
        if !included.iter().any(|name| name == file) {
            let msg = format!("{file} is not in STEPS, so it is never applied");
            places.push(Place::new(&format!("{DIRECTORY}/{file}"), 1, msg));
        }
    }
    places
}

/// Builds a [`Place`] at the start line of `span` in `steps.rs`.
fn list_place(span: proc_macro2::Span, msg: impl Into<String>) -> Place {
    Place::new(LIST, span.start().line.max(1), msg.into())
}

/// Fails with a [`Place`] if `attrs` contains a `cfg` or `cfg_attr` attribute.
fn reject_cfg(attrs: &[syn::Attribute], what: &str) -> std::result::Result<(), Place> {
    let found = attrs.iter().find(|a| {
        a.path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "cfg" || s.ident == "cfg_attr")
    });
    match found {
        Some(a) => Err(list_place(
            a.span(),
            format!("{what} may not use conditional compilation attributes"),
        )),
        None => Ok(()),
    }
}

/// Parses `steps.rs` and returns the expressions inside `const STEPS`'s array initializer.
fn steps_elements(list: &str) -> std::result::Result<Vec<syn::Expr>, Place> {
    let syntax = syn::parse_file(list)
        .map_err(|err| list_place(err.span(), format!("cannot parse {LIST}: {err}")))?;
    let mut constants = syntax.items.into_iter().filter_map(|item| match item {
        syn::Item::Const(c) if c.ident == "STEPS" => Some(c),
        _ => None,
    });
    let item = constants
        .next()
        .ok_or_else(|| Place::new(LIST, 1, "STEPS const not found"))?;
    if let Some(extra) = constants.next() {
        return Err(list_place(extra.span(), "STEPS is defined more than once"));
    }
    reject_cfg(&item.attrs, "STEPS")?;
    let span = item.expr.span();
    let inner = match *item.expr {
        syn::Expr::Reference(r) => {
            reject_cfg(&r.attrs, "STEPS expression")?;
            *r.expr
        }
        other => other,
    };
    match inner {
        syn::Expr::Array(a) => {
            reject_cfg(&a.attrs, "STEPS array")?;
            Ok(a.elems.into_iter().collect())
        }
        _ => Err(list_place(span, "STEPS is not an array literal")),
    }
}

/// Validates one `Step` struct literal in `STEPS` and returns its included SQL filename.
fn check_step(
    expected: usize,
    expr: &syn::Expr,
    files: &[String],
    places: &mut Vec<Place>,
) -> Option<String> {
    let label = format!("migration {expected} of STEPS");
    let syn::Expr::Struct(step) = expr else {
        places.push(list_place(
            expr.span(),
            format!("{label} is not a struct literal"),
        ));
        return None;
    };
    if let Err(place) = reject_cfg(&step.attrs, &label) {
        places.push(place);
        return None;
    }
    let cfg_errs: Vec<Place> = step
        .fields
        .iter()
        .filter_map(|f| reject_cfg(&f.attrs, &format!("{label} field")).err())
        .collect();
    if !cfg_errs.is_empty() {
        places.extend(cfg_errs);
        return None;
    }
    let field = |name| {
        step.fields
            .iter()
            .find(|f| matches!(&f.member, syn::Member::Named(id) if id == name))
    };
    match field("version") {
        None => places.push(list_place(step.span(), format!("{label} has no version"))),
        Some(f) => match step_version(&f.expr) {
            Ok(v) if v == expected => {}
            Ok(v) => places.push(list_place(
                f.span(),
                format!("{label} has the version {v}, not {expected}"),
            )),
            Err(why) => places.push(list_place(f.span(), format!("{label} {why}"))),
        },
    }
    let Some(sql) = field("sql") else {
        places.push(list_place(step.span(), format!("{label} has no sql field")));
        return None;
    };
    let name = match included_sql_filename(&sql.expr) {
        Ok(name) => name,
        Err(why) => {
            places.push(list_place(sql.span(), format!("{label} {why}")));
            return None;
        }
    };
    if !files.iter().any(|file| file == &name) {
        places.push(list_place(
            sql.span(),
            format!("{name} is not in {DIRECTORY}"),
        ));
    }
    let number = format!("{expected:04}_");
    if !name.starts_with(&number) {
        places.push(list_place(
            sql.span(),
            format!("{name} is {label} and is not numbered {number}"),
        ));
    }
    Some(name)
}

/// Parses a step's `version` field as a base-10 integer literal.
fn step_version(expr: &syn::Expr) -> std::result::Result<usize, String> {
    let syn::Expr::Lit(expr_lit) = expr else {
        return Err("has a non-integer version".to_owned());
    };
    if reject_cfg(&expr_lit.attrs, "version").is_err() {
        return Err("version may not use conditional compilation attributes".to_owned());
    }
    let syn::Lit::Int(lit) = &expr_lit.lit else {
        return Err("has a non-integer version".to_owned());
    };
    lit.base10_parse()
        .map_err(|err| format!("has an invalid version: {err}"))
}

/// Extracts the filename from `include_str!(...)`, requiring the exact canonical
/// relative path `../../schema/postgres/<filename>` with no intermediate traversal.
fn included_sql_filename(expr: &syn::Expr) -> std::result::Result<String, String> {
    let missing = || format!("does not include a file from {DIRECTORY}");
    let syn::Expr::Macro(expr_mac) = expr else {
        return Err(missing());
    };
    if reject_cfg(&expr_mac.attrs, "sql").is_err() {
        return Err("sql may not use conditional compilation attributes".to_owned());
    }
    if !expr_mac.mac.path.is_ident("include_str") {
        return Err(missing());
    }
    let lit = expr_mac
        .mac
        .parse_body::<syn::LitStr>()
        .map_err(|err| format!("has an invalid include_str! argument: {err}"))?;
    let value = lit.value();
    let Some(name) = value.strip_prefix(INCLUDE_PREFIX) else {
        return Err(missing());
    };
    let invalid = name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\\']);
    (!invalid).then(|| name.to_owned()).ok_or_else(missing)
}

#[cfg(test)]
mod tests;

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

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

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

/// The directory of the migrations and the file that lists them, from the root.
const DIRECTORY: &str = "crates/store/schema/postgres";
const LIST: &str = "crates/store/src/schema/steps.rs";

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
    let root = workspace.root();
    let list =
        std::fs::read_to_string(root.join(LIST)).with_context(|| format!("reading {LIST}"))?;
    let mut files = Vec::new();
    for entry in
        std::fs::read_dir(root.join(DIRECTORY)).with_context(|| format!("reading {DIRECTORY}"))?
    {
        let name = entry
            .with_context(|| format!("reading {DIRECTORY}"))?
            .file_name()
            .to_string_lossy()
            .into_owned();
        if Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
        {
            files.push(name);
        }
    }
    let mut places = find(&files, &list);
    for file in &files {
        let path = format!("{DIRECTORY}/{file}");
        let text =
            std::fs::read_to_string(root.join(&path)).with_context(|| format!("reading {path}"))?;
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

/// Lexically resolves a relative `include_str!` path from `LIST`'s directory without
/// reading the filesystem, rejecting absolute paths, backslashes, trailing slashes, and
/// paths escaping the repository root.
fn resolve_included_path(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() || raw.ends_with('/') || raw.contains('\\') {
        return None;
    }
    let mut parts: Vec<OsString> = Path::new(LIST)
        .parent()?
        .components()
        .map(|c| c.as_os_str().to_owned())
        .collect();
    for component in Path::new(raw).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(seg) => parts.push(seg.to_owned()),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts.into_iter().collect())
}

/// Extracts the filename from `include_str!(...)` after lexically verifying that its
/// resolved parent directory equals [`DIRECTORY`].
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
    let resolved = resolve_included_path(&lit.value()).ok_or_else(missing)?;
    if resolved.parent() != Some(Path::new(DIRECTORY)) {
        return Err(missing());
    }
    resolved
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .ok_or_else(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::assert_places;

    const NONE: [String; 0] = [];
    const BASE: &str = "0001_baseline.sql";
    const EXTRA: &str = "0002_extra.sql";
    const INC: &str = "include_str!(\"../../schema/postgres/0001_baseline.sql\")";
    const STEP1: &str =
        "Step { version: 1, sql: include_str!(\"../../schema/postgres/0001_baseline.sql\") }";

    fn list(steps: &[(usize, &str)]) -> String {
        let entries: Vec<String> = steps
            .iter()
            .map(|(v, n)| format!("    Step {{\n        version: {v},\n        sql: include_str!(\"../../schema/postgres/{n}\"),\n    }},"))
            .collect();
        format!(
            "const STEPS: [Step; {}] = [\n{}\n];\n",
            steps.len(),
            entries.join("\n")
        )
    }

    fn find_text(files: &[&str], src: &str) -> Vec<String> {
        let owned: Vec<String> = files.iter().map(|f| (*f).to_owned()).collect();
        find(&owned, src).iter().map(ToString::to_string).collect()
    }

    fn found(files: &[&str], inc: &[&str]) -> Vec<String> {
        let steps: Vec<_> = inc.iter().enumerate().map(|(i, n)| (i + 1, *n)).collect();
        find_text(files, &list(&steps))
    }

    #[test]
    fn steps_list_mismatches_and_comments_are_checked() {
        let l7 = format!("{LIST}:7");
        let l8 = format!("{LIST}:8");
        let e1 = format!("{DIRECTORY}/{EXTRA}:1");
        assert_places(
            &find_text(&[BASE, EXTRA], &list(&[(1, BASE), (1, EXTRA)])),
            &[(&l7, "the version 1, not 2")],
        );
        assert_places(&found(&[BASE, EXTRA], &[BASE]), &[(&e1, "not in STEPS")]);
        assert_places(
            &found(&[BASE], &[BASE, "0002_gone.sql"]),
            &[(&l8, "0002_gone.sql is not in")],
        );
        assert_places(
            &found(&[BASE, "0003_skip.sql"], &[BASE, "0003_skip.sql"]),
            &[(&l8, "not numbered 0002_")],
        );
        let dead =
            format!("Step {{ version: 2, sql: include_str!(\"../../schema/postgres/{EXTRA}\") }}");
        for src in [
            format!("const STEPS: [Step; 1] = [{STEP1}, // {dead}\n];"),
            format!("const STEPS: [Step; 1] = [{STEP1}, /* {dead} */];"),
        ] {
            assert_places(&find_text(&[BASE, EXTRA], &src), &[(&e1, "not in STEPS")]);
        }
    }

    #[test]
    fn conditional_compilation_attributes_are_refused() {
        let cases = [
            format!("#[cfg(all())] const STEPS: [Step; 1] = [{STEP1}];"),
            format!("const STEPS: &[Step] = #[cfg(all())] &[{STEP1}];"),
            format!("const STEPS: &[Step] = & #[cfg(all())] [{STEP1}];"),
            format!("const STEPS: [Step; 1] = [#[cfg(any())] {STEP1}];"),
            format!("const STEPS: [Step; 1] = [Step {{ #[cfg(any())] version: 1, sql: {INC} }}];"),
            format!(
                "const STEPS: [Step; 1] = [Step {{ version: 1, #[cfg_attr(all(), allow(unused))] sql: {INC} }}];"
            ),
            format!("const STEPS: [Step; 1] = [Step {{ version: #[cfg(any())] 1, sql: {INC} }}];"),
            format!("const STEPS: [Step; 1] = [Step {{ version: 1, sql: #[cfg(any())] {INC} }}];"),
        ];
        for src in &cases {
            let got = find_text(&[BASE], src);
            assert!(
                got.iter()
                    .any(|p| p.contains("conditional compilation attributes")),
                "{src}: {got:?}"
            );
        }
    }

    #[test]
    fn include_str_outside_migrations_directory_is_refused() {
        for bad in [
            "../../other/schema/postgres/0001_baseline.sql",
            "/crates/store/schema/postgres/0001_baseline.sql",
            "../../../../../crates/store/schema/postgres/0001_baseline.sql",
            "../../schema/postgres/sub/0001_baseline.sql",
            "../../schema/postgres/",
        ] {
            let src = format!(
                "const STEPS: [Step; 1] = [Step {{ version: 1, sql: include_str!(\"{bad}\") }}];"
            );
            let got = find_text(&[BASE], &src);
            assert!(
                got.iter()
                    .any(|p| p.contains("does not include a file from")),
                "{bad:?}: {got:?}"
            );
        }
    }

    fn stmt_places(text: &str) -> Vec<String> {
        transaction_places("x.sql", text)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn transaction_control_and_concurrently_rules() {
        let cases = "BEGIN;|begin work;|BEGIN TRANSACTION ISOLATION LEVEL SERIALIZABLE;\
                     |START TRANSACTION;|COMMIT;|COMMIT ;|COMMIT WORK;|commit transaction;\
                     |COMMIT PREPARED 'x';|END;|end work;|ROLLBACK;|ROLLBACK TO SAVEPOINT a;\
                     |ROLLBACK PREPARED 'x';|ABORT;|SAVEPOINT a;|RELEASE SAVEPOINT a;\
                     |RELEASE a;|PREPARE TRANSACTION 'x';|CREATE INDEX CONCURRENTLY a ON b (c);\
                     |CREATE UNIQUE INDEX CONCURRENTLY a ON b (c);|DROP INDEX CONCURRENTLY a;\
                     |REINDEX INDEX CONCURRENTLY a;|ALTER TABLE t DETACH PARTITION p CONCURRENTLY;";
        for stmt in cases.split('|') {
            let got = stmt_places(&format!("SELECT 1;\n{stmt}\n"));
            assert_eq!(got.len(), 1, "{stmt}: {got:?}");
            assert!(got[0].starts_with("x.sql:2: `"), "{stmt}: {got:?}");
        }
        assert_places(
            &stmt_places("UPDATE t SET a = 1; COMMIT;\nCOMMIT\n  WORK\n;\n"),
            &[
                ("x.sql:1", "COMMIT;` cannot run"),
                ("x.sql:2", "`COMMIT` cannot run"),
            ],
        );
        let safe = "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  \
                    SAVEPOINT_COUNT := 1;\n  RETURN NEW;\nEND;\n$$;\n\
                    DO $body$ BEGIN PERFORM 1; END $body$;\n/*\nCOMMIT;\n*/\n\
                    COMMENT ON TABLE t IS 'Updated concurrently; COMMIT; it''s said';\n\
                    CREATE INDEX \"concurrently\" ON t (c);\n-- ROLLBACK;\n\
                    CREATE TABLE u (begin_at timestamptz, ended boolean);\n\
                    SELECT CASE WHEN true THEN 1 END;\n\
                    REFRESH MATERIALIZED VIEW CONCURRENTLY v;\nALTER TABLE t DETACH PARTITION p;\n";
        assert_eq!(stmt_places(safe), NONE);
        let atomic = "CREATE FUNCTION f(x int) RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n  \
                      SELECT CASE WHEN x > 0 THEN 1 END;\n  SELECT 2;\nEND;\n\
                      CREATE PROCEDURE p() BEGIN ATOMIC INSERT INTO t VALUES (1); END;\nCOMMIT;\n\
                      CREATE FUNCTION e() RETURNS void LANGUAGE sql BEGIN ATOMIC END;\nCOMMIT;\n";
        assert_places(
            &stmt_places(atomic),
            &[("x.sql:7", "`COMMIT;`"), ("x.sql:9", "`COMMIT;`")],
        );
        assert_places(
            &stmt_places(
                "CREATE TABLE probe$a$b (id int);\nCREATE INDEX CONCURRENTLY a ON b (c);\n",
            ),
            &[("x.sql:2", "CONCURRENTLY")],
        );
    }
}

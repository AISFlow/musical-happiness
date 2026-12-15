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

/// The directory of the migrations and the file that lists them, from the root.
const DIRECTORY: &str = "crates/store/schema/postgres";
const LIST: &str = "crates/store/src/schema/steps.rs";

/// How the list includes a file, before its name.
const INCLUDED: &str = "/schema/postgres/";

/// The leading words of the statements that open, end or mark a transaction, which a
/// migration, run in one transaction of its own, may not hold. `COMMIT PREPARED` and
/// `ROLLBACK PREPARED` lead with `commit` and `rollback`; `WORK` and `TRANSACTION` may
/// follow any of them.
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

/// The statements that cannot run inside a transaction block when they hold
/// `CONCURRENTLY`, by their leading words: building, dropping or rebuilding an index,
/// and `ALTER TABLE … DETACH PARTITION … CONCURRENTLY`.
const OUTSIDE_A_TRANSACTION: [&[&str]; 5] = [
    &["create", "index"],
    &["create", "unique", "index"],
    &["drop", "index"],
    &["reindex"],
    &["alter", "table"],
];

/// The word that takes the statements of [`OUTSIDE_A_TRANSACTION`] out of a transaction.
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
            .is_some_and(|extension| extension.eq_ignore_ascii_case("sql"))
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

/// The statements of a migration that control its transaction (their leading words are
/// one of [`TRANSACTION_CONTROL`]) or cannot run inside one (one of
/// [`OUTSIDE_A_TRANSACTION`] with `CONCURRENTLY`; `ALTER TABLE` only to detach), read after
/// comments, literals and dollar-quoted bodies are blanked, so a function's
/// `BEGIN … END` is no statement of the migration. Each is told at the line where it
/// starts.
pub(crate) fn transaction_places(path: &str, text: &str) -> Vec<Place> {
    let code = sql::code_of(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut places = Vec::new();
    for (line, statement) in sql::statements(&code) {
        let words = sql::words(statement);
        let leads = |leading: &[&str]| {
            words.len() >= leading.len()
                && words
                    .iter()
                    .zip(leading.iter())
                    .all(|(word, wanted)| word == wanted)
        };
        let has = |wanted: &str| words.iter().any(|word| word == wanted);
        let controls = TRANSACTION_CONTROL.iter().any(|leading| leads(leading));
        let outside = has(CONCURRENTLY)
            && OUTSIDE_A_TRANSACTION.iter().any(|leading| leads(leading))
            && (!leads(&["alter", "table"]) || has("detach"));
        if controls || outside {
            let shown = lines.get(line - 1).map_or("", |shown| shown.trim());
            places.push(Place::new(
                path,
                line,
                format!("`{shown}` cannot run in the one transaction of a migration"),
            ));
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

/// Parses `steps.rs` and returns the expressions inside `const STEPS`'s array initializer.
fn steps_elements(list: &str) -> std::result::Result<Vec<syn::Expr>, Place> {
    let syntax = syn::parse_file(list)
        .map_err(|err| list_place(err.span(), format!("cannot parse {LIST}: {err}")))?;
    let Some(item) = syntax.items.into_iter().find_map(|item| match item {
        syn::Item::Const(constant) if constant.ident == "STEPS" => Some(constant),
        _ => None,
    }) else {
        return Err(Place::new(LIST, 1, "STEPS const not found"));
    };
    let span = item.expr.span();
    let inner = match *item.expr {
        syn::Expr::Reference(reference) => *reference.expr,
        other => other,
    };
    match inner {
        syn::Expr::Array(array) => Ok(array.elems.into_iter().collect()),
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
    let mut err = |s, msg: String| places.push(list_place(s, msg));
    let syn::Expr::Struct(step) = expr else {
        err(
            expr.span(),
            format!("migration {expected} of STEPS is not a struct literal"),
        );
        return None;
    };
    let field = |name| {
        step.fields
            .iter()
            .find(|f| matches!(&f.member, syn::Member::Named(id) if id == name))
    };
    match field("version") {
        None => err(
            step.span(),
            format!("migration {expected} of STEPS has no version"),
        ),
        Some(f) => match step_version(&f.expr) {
            Ok(v) if v == expected => {}
            Ok(v) => err(
                f.span(),
                format!("migration {expected} of STEPS has the version {v}, not {expected}"),
            ),
            Err(why) => err(f.span(), format!("migration {expected} of STEPS {why}")),
        },
    }
    let Some(sql) = field("sql") else {
        err(
            step.span(),
            format!("migration {expected} of STEPS has no sql field"),
        );
        return None;
    };
    let name = match included_sql_filename(&sql.expr) {
        Ok(name) => name,
        Err(why) => {
            err(sql.span(), format!("migration {expected} of STEPS {why}"));
            return None;
        }
    };
    if !files.iter().any(|file| file == &name) {
        err(sql.span(), format!("{name} is not in {DIRECTORY}"));
    }
    let number = format!("{expected:04}_");
    if !name.starts_with(&number) {
        err(
            sql.span(),
            format!("{name} is migration {expected} of STEPS and is not numbered {number}"),
        );
    }
    Some(name)
}

/// Parses a step's `version` field as a base-10 integer literal.
fn step_version(expr: &syn::Expr) -> std::result::Result<usize, String> {
    let syn::Expr::Lit(expr_lit) = expr else {
        return Err("has a non-integer version".to_owned());
    };
    let syn::Lit::Int(lit) = &expr_lit.lit else {
        return Err("has a non-integer version".to_owned());
    };
    lit.base10_parse()
        .map_err(|err| format!("has an invalid version: {err}"))
}

/// Extracts the filename from `include_str!(".../schema/postgres/<name>")`.
fn included_sql_filename(expr: &syn::Expr) -> std::result::Result<String, String> {
    let missing = || format!("does not include a file from {DIRECTORY}");
    let syn::Expr::Macro(expr_mac) = expr else {
        return Err(missing());
    };
    if !expr_mac.mac.path.is_ident("include_str") {
        return Err(missing());
    }
    let lit = expr_mac
        .mac
        .parse_body::<syn::LitStr>()
        .map_err(|err| format!("has an invalid include_str! argument: {err}"))?;
    let path = lit.value();
    let (_, name) = path.split_once(INCLUDED).ok_or_else(missing)?;
    (!name.is_empty() && !name.contains('/'))
        .then(|| name.to_owned())
        .ok_or_else(missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::assert_places;

    /// What a probe that passes finds.
    const NONE: [String; 0] = [];

    /// A valid Rust `STEPS` definition from `(version, filename)` pairs.
    fn list(steps: &[(usize, &str)]) -> String {
        let entries = steps
            .iter()
            .map(|(version, name)| {
                format!(
                    "    Step {{\n        version: {version},\n        sql: include_str!(\"../../schema/postgres/{name}\"),\n    }},"
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!("const STEPS: [Step; {}] = [\n{entries}\n];\n", steps.len())
    }

    fn found(files: &[&str], included: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
        let steps: Vec<(usize, &str)> = included
            .iter()
            .enumerate()
            .map(|(position, name)| (position + 1, *name))
            .collect();
        find(&files, &list(&steps))
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_version_that_is_not_its_place_is_refused() {
        let files = ["0001_baseline.sql".to_owned(), "0002_extra.sql".to_owned()];
        let found: Vec<String> = find(
            &files,
            &list(&[(1, "0001_baseline.sql"), (1, "0002_extra.sql")]),
        )
        .iter()
        .map(ToString::to_string)
        .collect();
        assert_places(
            &found,
            &[("crates/store/src/schema/steps.rs:7", "the version 1, not 2")],
        );
    }

    #[test]
    fn a_file_the_list_does_not_name_is_refused() {
        assert_places(
            &found(
                &["0001_baseline.sql", "0002_extra.sql"],
                &["0001_baseline.sql"],
            ),
            &[(
                "crates/store/schema/postgres/0002_extra.sql:1",
                "not in STEPS",
            )],
        );
    }

    #[test]
    fn a_named_file_that_is_missing_or_misnumbered_is_refused() {
        assert_places(
            &found(
                &["0001_baseline.sql"],
                &["0001_baseline.sql", "0002_gone.sql"],
            ),
            &[(
                "crates/store/src/schema/steps.rs:8",
                "0002_gone.sql is not in",
            )],
        );
        assert_places(
            &found(
                &["0001_baseline.sql", "0003_skip.sql"],
                &["0001_baseline.sql", "0003_skip.sql"],
            ),
            &[("crates/store/src/schema/steps.rs:8", "not numbered 0002_")],
        );
    }

    #[test]
    fn commented_out_steps_are_ignored_by_ast_parser() {
        let files = ["0001_baseline.sql".to_owned(), "0002_extra.sql".to_owned()];
        let live =
            "Step { version: 1, sql: include_str!(\"../../schema/postgres/0001_baseline.sql\") },";
        let dead =
            "Step { version: 2, sql: include_str!(\"../../schema/postgres/0002_extra.sql\") },";
        for src in [
            format!("const STEPS: [Step; 1] = [{live} // {dead}\n];"),
            format!("const STEPS: [Step; 1] = [{live} /* {dead} */];"),
        ] {
            let found: Vec<String> = find(&files, &src).iter().map(ToString::to_string).collect();
            assert_places(
                &found,
                &[(
                    "crates/store/schema/postgres/0002_extra.sql:1",
                    "not in STEPS",
                )],
            );
        }
    }

    /// The places of a migration, as text.
    fn statement_places(text: &str) -> Vec<String> {
        transaction_places("x.sql", text)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_statement_that_controls_the_transaction_is_refused() {
        for statement in [
            "BEGIN;",
            "begin work;",
            "BEGIN TRANSACTION ISOLATION LEVEL SERIALIZABLE;",
            "START TRANSACTION;",
            "COMMIT;",
            "COMMIT ;",
            "COMMIT WORK;",
            "commit transaction;",
            "COMMIT PREPARED 'x';",
            "END;",
            "end work;",
            "ROLLBACK;",
            "ROLLBACK TO SAVEPOINT a;",
            "ROLLBACK PREPARED 'x';",
            "ABORT;",
            "SAVEPOINT a;",
            "RELEASE SAVEPOINT a;",
            "RELEASE a;",
            "PREPARE TRANSACTION 'x';",
            "CREATE INDEX CONCURRENTLY a ON b (c);",
        ] {
            let found = statement_places(&format!("SELECT 1;\n{statement}\n"));
            assert_eq!(found.len(), 1, "{statement}: {found:?}");
            assert!(found[0].starts_with("x.sql:2: `"), "{statement}: {found:?}");
        }
        // A statement after another on its line, and one over several lines.
        assert_places(
            &statement_places("UPDATE t SET a = 1; COMMIT;\nCOMMIT\n  WORK\n;\n"),
            &[
                ("x.sql:1", "COMMIT;` cannot run"),
                ("x.sql:2", "`COMMIT` cannot run"),
            ],
        );
    }

    #[test]
    fn bodies_comments_and_literals_hold_no_statement() {
        let text = "CREATE FUNCTION f() RETURNS trigger LANGUAGE plpgsql AS $$\nBEGIN\n  \
                    SAVEPOINT_COUNT := 1;\n  RETURN NEW;\nEND;\n$$;\n\
                    DO $body$ BEGIN PERFORM 1; END $body$;\n\
                    /* Build this index non-concurrently: the server is stopped.\nCOMMIT;\n*/\n\
                    COMMENT ON TABLE t IS 'Updated concurrently; COMMIT; it''s said';\n\
                    CREATE INDEX \"concurrently\" ON t (c);\n\
                    -- ROLLBACK;\n\
                    CREATE TABLE u (begin_at timestamptz, ended boolean);\n\
                    SELECT CASE WHEN true THEN 1 END;\n";
        assert_eq!(statement_places(text), NONE);
    }

    #[test]
    fn a_sql_standard_body_is_one_statement() {
        let text = "CREATE FUNCTION f(x int) RETURNS int LANGUAGE sql\nBEGIN ATOMIC\n  \
                    SELECT CASE WHEN x > 0 THEN 1 END;\n  SELECT 2;\nEND;\n\
                    CREATE PROCEDURE p() BEGIN ATOMIC INSERT INTO t VALUES (1); END;\nCOMMIT;\n\
                    CREATE FUNCTION e() RETURNS void LANGUAGE sql BEGIN ATOMIC END;\nCOMMIT;\n";
        // An empty body closes where it opens.
        assert_places(
            &statement_places(text),
            &[("x.sql:7", "`COMMIT;`"), ("x.sql:9", "`COMMIT;`")],
        );
    }

    #[test]
    fn a_dollar_inside_an_identifier_opens_no_quote() {
        assert_places(
            &statement_places(
                "CREATE TABLE probe$a$b (id int);\nCREATE INDEX CONCURRENTLY a ON b (c);\n",
            ),
            &[("x.sql:2", "CONCURRENTLY")],
        );
    }

    #[test]
    fn concurrently_is_refused_only_where_it_leaves_the_transaction() {
        for statement in [
            "CREATE UNIQUE INDEX CONCURRENTLY a ON b (c);",
            "DROP INDEX CONCURRENTLY a;",
            "REINDEX INDEX CONCURRENTLY a;",
            "ALTER TABLE t DETACH PARTITION p CONCURRENTLY;",
        ] {
            assert_eq!(statement_places(statement).len(), 1, "{statement}");
        }
        assert_eq!(
            statement_places(
                "REFRESH MATERIALIZED VIEW CONCURRENTLY v;\nALTER TABLE t DETACH PARTITION p;\n"
            ),
            NONE
        );
    }
}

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
//! that ends the transaction or needs to run outside one ([`OUTSIDE_A_TRANSACTION`]):
//! `CREATE INDEX CONCURRENTLY` fails there, and a `COMMIT` between batches would leave
//! half a migration applied and recorded as none.

use std::path::Path;

use anyhow::{Context as _, Result};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};

pub(crate) const GUARD: Guard = Guard {
    name: "migrations and STEPS",
    switch: Switch::On,
    fix: "before launch fold the change into 0001_baseline.sql; after it, add the file to \
          STEPS in crates/store/src/schema/steps.rs, numbered after the last; a statement \
          that cannot run in one transaction (CONCURRENTLY, COMMIT) is dropped or becomes an \
          operator's step outside the migrations",
};

/// The directory of the migrations and the file that lists them, from the root.
const DIRECTORY: &str = "crates/store/schema/postgres";
const LIST: &str = "crates/store/src/schema/steps.rs";

/// How the list includes a file, before its name.
const INCLUDED: &str = "/schema/postgres/";

/// What a migration may not hold, in lowercase: a word anywhere, or a statement alone.
const OUTSIDE_A_TRANSACTION: [&str; 3] = ["concurrently", "commit;", "rollback;"];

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

/// The lines of a migration that end its transaction or need to run outside one: a
/// statement `COMMIT;` or `ROLLBACK;` alone on its line, and the word `CONCURRENTLY`
/// anywhere but in a comment. (`END;`, which PostgreSQL also reads as a commit, is left
/// alone: it closes every block of a function.)
pub(crate) fn transaction_places(path: &str, text: &str) -> Vec<Place> {
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let code = line.split("--").next().unwrap_or("").trim().to_lowercase();
            let alone = OUTSIDE_A_TRANSACTION[1..].contains(&code.as_str());
            let concurrent = code
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word == OUTSIDE_A_TRANSACTION[0]);
            (alone || concurrent).then(|| {
                Place::new(
                    path,
                    index + 1,
                    format!(
                        "`{}` cannot run in the one transaction of a migration",
                        line.trim()
                    ),
                )
            })
        })
        .collect()
}

/// The places where the files of the directory and the list disagree.
pub(crate) fn find(files: &[String], list: &str) -> Vec<Place> {
    let mut places = Vec::new();
    let included: Vec<(usize, &str)> = list
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let at = line.find(INCLUDED)?;
            let name = line[at + INCLUDED.len()..].split('"').next()?;
            Some((index + 1, name))
        })
        .collect();
    for file in files {
        if !included.iter().any(|(_, name)| name == file) {
            places.push(Place::new(
                &format!("{DIRECTORY}/{file}"),
                1,
                format!("{file} is not in STEPS, so it is never applied"),
            ));
        }
    }
    for (position, (line, name)) in included.iter().enumerate() {
        if !files.iter().any(|file| file == name) {
            places.push(Place::new(
                LIST,
                *line,
                format!("{name} is not in {DIRECTORY}"),
            ));
        }
        let number = format!("{:04}_", position + 1);
        if !name.starts_with(&number) {
            places.push(Place::new(
                LIST,
                *line,
                format!(
                    "{name} is migration {} of STEPS and is not numbered {number}",
                    position + 1
                ),
            ));
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a probe that passes finds.
    const NONE: [String; 0] = [];

    fn list(names: &[&str]) -> String {
        names
            .iter()
            .map(|name| format!("    sql: include_str!(\"../../schema/postgres/{name}\"),"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn found(files: &[&str], included: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|file| (*file).to_owned()).collect();
        find(&files, &list(included))
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_file_the_list_does_not_name_is_refused() {
        assert_eq!(
            found(
                &["0001_baseline.sql", "0002_extra.sql"],
                &["0001_baseline.sql"]
            ),
            [
                "crates/store/schema/postgres/0002_extra.sql:1: 0002_extra.sql is not in STEPS, so it is never applied"
            ]
        );
    }

    #[test]
    fn a_named_file_that_is_missing_or_misnumbered_is_refused() {
        assert_eq!(
            found(
                &["0001_baseline.sql"],
                &["0001_baseline.sql", "0002_gone.sql"]
            ),
            [
                "crates/store/src/schema/steps.rs:2: 0002_gone.sql is not in crates/store/schema/postgres"
            ]
        );
        assert_eq!(
            found(
                &["0001_baseline.sql", "0003_skip.sql"],
                &["0001_baseline.sql", "0003_skip.sql"]
            ),
            [
                "crates/store/src/schema/steps.rs:2: 0003_skip.sql is migration 2 of STEPS and is not numbered 0002_"
            ]
        );
    }

    #[test]
    fn a_statement_outside_one_transaction_is_refused() {
        let text = "CREATE INDEX CONCURRENTLY a ON b (c);\nCOMMIT;\n-- COMMIT; in a comment\n\
                    CREATE FUNCTION f() RETURNS void AS $$ BEGIN\n  PERFORM 1;\nEND;\n$$;\n\
                    create index concurrently_named on b (c);\n";
        let found: Vec<String> = transaction_places("x.sql", text)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            found,
            [
                "x.sql:1: `CREATE INDEX CONCURRENTLY a ON b (c);` cannot run in the one transaction of a migration",
                "x.sql:2: `COMMIT;` cannot run in the one transaction of a migration",
            ]
        );
    }

    #[test]
    fn the_workspace_passes() {
        crate::guards::run_one((GUARD, places)).expect("the migrations are the list's");
        assert_eq!(
            found(
                &["0001_baseline.sql", "0002_a.sql"],
                &["0001_baseline.sql", "0002_a.sql"]
            ),
            NONE
        );
    }
}

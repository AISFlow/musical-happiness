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

fn assert_refused(src: &str, needle: &str) {
    let got = find_text(&[BASE], src);
    assert!(got.iter().any(|p| p.contains(needle)), "{src}: {got:?}");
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
        assert_refused(src, "conditional compilation attributes");
    }
}

#[test]
fn include_str_outside_migrations_directory_is_refused() {
    let bad = "../../other/schema/postgres/0001_baseline.sql\
        |/crates/store/schema/postgres/0001_baseline.sql\
        |../../../../../crates/store/schema/postgres/0001_baseline.sql\
        |../../schema/sub/../postgres/0001_baseline.sql\
        |./../../schema/postgres/0001_baseline.sql\
        |../../schema/postgres/./0001_baseline.sql\
        |../../schema/postgres/sub/../0001_baseline.sql\
        |../../schema/postgres/sub/0001_baseline.sql\
        |../../schema/postgres/|../../schema/postgres/.|../../schema/postgres/..";
    for p in bad.split('|') {
        let s = format!(
            "const STEPS: [Step; 1] = [Step {{ version: 1, sql: include_str!(\"{p}\") }}];"
        );
        assert_refused(&s, "does not include a file from");
    }
}

#[cfg(unix)]
#[test]
fn symlinks_in_migrations_directory_are_refused() {
    use crate::files::testing;
    let root = testing::scratch("migrations-symlink");
    testing::write(&root, LIST, &list(&[(1, BASE)]));
    testing::write(&root, &format!("{DIRECTORY}/{BASE}"), "SELECT 1;\n");
    let link = format!("{DIRECTORY}/0002_link.sql");
    std::os::unix::fs::symlink(root.join(format!("{DIRECTORY}/{BASE}")), root.join(&link))
        .expect("symlink is created");
    let (_, places) = places_in(&root).expect("places_in runs");
    let shown: Vec<String> = places.iter().map(ToString::to_string).collect();
    assert_places(
        &shown,
        &[(&format!("{link}:1"), "may not contain symlinks")],
    );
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
        &stmt_places("CREATE TABLE probe$a$b (id int);\nCREATE INDEX CONCURRENTLY a ON b (c);\n"),
        &[("x.sql:2", "CONCURRENTLY")],
    );
}

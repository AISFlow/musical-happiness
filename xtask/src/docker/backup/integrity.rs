//! Post-restore integrity checks for PostgreSQL 18 security and PIPA immutable ledgers:
//! verifies that `operator_audit_log` preserved every pre-backup entry and gained only
//! the two admin-socket entries recorded by `restore.sh` (`reindex_search`,
//! `reconcile_files`), that all four PIPA immutability triggers remain active and block
//! `UPDATE`/`DELETE`, that `_sqlx_migrations` stays read-only for role `fvoci`, that
//! `pg_stat_statements` stays confined to database `postgres`, and that every `public`
//! trigger function keeps its pinned `search_path` and owner-only `EXECUTE` privileges.

use std::collections::BTreeMap;

use anyhow::{Result, bail, ensure};

use super::super::Trial;
use super::super::checks::as_the_server_role;
use crate::steps::say;

/// The four PIPA immutable ledgers and their `BEFORE UPDATE OR DELETE` trigger names.
const PIPA_TRIGGERS: [(&str, &str); 4] = [
    ("operator_audit_log", "operator_audit_log_is_kept"),
    ("admin_privilege_log", "admin_privilege_log_is_kept"),
    ("privacy_destruction_log", "privacy_destruction_log_is_kept"),
    ("user_consent_log", "user_consent_log_is_kept"),
];

/// Expected actions appended to `operator_audit_log` by `restore.sh` via the admin socket.
const RESTORE_AUDIT_ACTIONS: [&str; 2] = ["reconcile_files", "reindex_search"];

/// Runs a superuser `psql` query against `dbname` and returns trimmed stdout.
fn psql_as_postgres(trial: &Trial, dbname: &str, sql: &str) -> Result<String> {
    let answer = trial.compose(&[
        "exec",
        "-T",
        "postgres",
        "psql",
        "--username=postgres",
        &format!("--dbname={dbname}"),
        "--no-psqlrc",
        "--no-align",
        "--tuples-only",
        "--set",
        "ON_ERROR_STOP=1",
        "--command",
        sql,
    ])?;
    ensure!(answer.succeeded, "psql ({dbname}) failed: {}", answer.error);
    Ok(answer.output)
}

/// Reads `(id, action)` rows from `operator_audit_log`, ordered by `id`.
pub(super) fn operator_audit_rows(trial: &Trial) -> Result<Vec<(String, String)>> {
    let out = psql_as_postgres(
        trial,
        "fvoci",
        "SELECT id::text || '|' || action FROM operator_audit_log ORDER BY id",
    )?;
    parse_audit_rows(&out)
}

/// Parses `id|action` lines returned by [`operator_audit_rows`].
fn parse_audit_rows(output: &str) -> Result<Vec<(String, String)>> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let Some((id, action)) = line.split_once('|') else {
                bail!("unexpected operator_audit_log row: {line}");
            };
            Ok((id.to_owned(), action.to_owned()))
        })
        .collect()
}

/// Verifies that every pre-backup `operator_audit_log` entry survived intact and that the
/// only rows appended during `restore.sh` are `reconcile_files` and `reindex_search`.
pub(super) fn verify_operator_audit_after_restore(
    before: &[(String, String)],
    after: &[(String, String)],
) -> Result<()> {
    let after_map: BTreeMap<&str, &str> = after
        .iter()
        .map(|(id, action)| (id.as_str(), action.as_str()))
        .collect();
    let mut before_ids = BTreeMap::new();
    for (id, action) in before {
        let Some(restored_action) = after_map.get(id.as_str()) else {
            bail!("operator_audit_log entry {id} ({action}) is missing after restore");
        };
        ensure!(
            *restored_action == action.as_str(),
            "operator_audit_log entry {id} changed action from {action} to {restored_action}"
        );
        before_ids.insert(id.as_str(), action.as_str());
    }
    let mut added: Vec<&str> = after
        .iter()
        .filter(|(id, _)| !before_ids.contains_key(id.as_str()))
        .map(|(_, action)| action.as_str())
        .collect();
    added.sort_unstable();
    ensure!(
        added == RESTORE_AUDIT_ACTIONS,
        "operator_audit_log gained {added:?} after restore, expected {RESTORE_AUDIT_ACTIONS:?}"
    );
    Ok(())
}

/// Verifies PIPA immutability triggers, `_sqlx_migrations` read-only lock,
/// `pg_stat_statements` isolation, and trigger function privileges after `restore.sh`.
pub(super) fn verify_post_restore_security(trial: &Trial) -> Result<()> {
    verify_pipa_triggers(trial)?;
    verify_migrations_lock(trial)?;
    verify_pg_stat_statements_and_functions(trial)?;
    say(
        "    PIPA triggers, _sqlx_migrations lock, pg_stat_statements and function ACLs survived restore",
    );
    Ok(())
}

fn verify_pipa_triggers(trial: &Trial) -> Result<()> {
    for (table, trigger) in PIPA_TRIGGERS {
        let query = format!(
            "SELECT count(*) FROM pg_trigger t \
             JOIN pg_class c ON c.oid = t.tgrelid \
             JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE n.nspname = 'public' AND c.relname = '{table}' \
               AND t.tgname = '{trigger}' AND t.tgenabled = 'O' AND NOT t.tgisinternal"
        );
        let enabled = psql_as_postgres(trial, "fvoci", &query)?;
        ensure!(
            enabled == "1",
            "PIPA immutability trigger {trigger} on {table} is not enabled after restore ({enabled})"
        );
    }
    for (label, statement) in [
        (
            "UPDATE operator_audit_log",
            "UPDATE operator_audit_log SET reason = 'tampered'",
        ),
        (
            "DELETE operator_audit_log",
            "DELETE FROM operator_audit_log",
        ),
        (
            "UPDATE admin_privilege_log",
            "UPDATE admin_privilege_log SET reason = 'tampered'",
        ),
        (
            "DELETE admin_privilege_log",
            "DELETE FROM admin_privilege_log",
        ),
    ] {
        let attempt = as_the_server_role(trial, statement)?;
        ensure!(
            !attempt.succeeded && attempt.error.contains("is not changed or removed"),
            "{label} as role fvoci was not blocked after restore: {} {}",
            attempt.output,
            attempt.error
        );
    }
    Ok(())
}

fn verify_migrations_lock(trial: &Trial) -> Result<()> {
    let privs = psql_as_postgres(
        trial,
        "fvoci",
        "SELECT has_table_privilege('fvoci', 'public._sqlx_migrations', 'SELECT') || '|' || \
         has_table_privilege('fvoci', 'public._sqlx_migrations', 'INSERT') || '|' || \
         has_table_privilege('fvoci', 'public._sqlx_migrations', 'UPDATE') || '|' || \
         has_table_privilege('fvoci', 'public._sqlx_migrations', 'DELETE') || '|' || \
         has_table_privilege('fvoci', 'public._sqlx_migrations', 'TRUNCATE')",
    )?;
    ensure!(
        privs == "true|false|false|false|false",
        "role fvoci has unexpected _sqlx_migrations privileges after restore: {privs}"
    );
    let delete_attempt = as_the_server_role(trial, "DELETE FROM _sqlx_migrations")?;
    ensure!(
        !delete_attempt.succeeded && delete_attempt.error.contains("permission denied"),
        "role fvoci was allowed to delete from _sqlx_migrations after restore: {} {}",
        delete_attempt.output,
        delete_attempt.error
    );
    Ok(())
}

fn verify_pg_stat_statements_and_functions(trial: &Trial) -> Result<()> {
    let in_postgres = psql_as_postgres(
        trial,
        "postgres",
        "SELECT count(*) FROM pg_extension WHERE extname = 'pg_stat_statements'",
    )?;
    ensure!(
        in_postgres == "1",
        "pg_stat_statements extension missing in database postgres after restore"
    );
    let in_fvoci = psql_as_postgres(
        trial,
        "fvoci",
        "SELECT count(*) FROM pg_extension WHERE extname = 'pg_stat_statements'",
    )?;
    ensure!(
        in_fvoci == "0",
        "pg_stat_statements unexpectedly installed in database fvoci after restore"
    );
    let bad_funcs = psql_as_postgres(
        trial,
        "fvoci",
        "SELECT p.proname FROM pg_proc AS p \
         WHERE p.pronamespace = 'public'::regnamespace \
           AND (p.prosecdef \
                OR NOT ('search_path=public, pg_temp' = ANY(COALESCE(p.proconfig, ARRAY[]::text[]))) \
                OR EXISTS (SELECT 1 FROM aclexplode(COALESCE(p.proacl, acldefault('f', p.proowner))) AS a \
                           WHERE a.grantee <> p.proowner AND a.privilege_type = 'EXECUTE'))",
    )?;
    ensure!(
        bad_funcs.is_empty(),
        "public trigger functions lost search_path or EXECUTE isolation after restore: {bad_funcs}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::*;

    #[test]
    fn parse_audit_rows_reads_id_action_pairs() {
        let rows = parse_audit_rows("id-1|update_policies\nid-2|reindex_search\n")
            .expect("valid id|action lines");
        assert_eq!(
            rows,
            vec![
                ("id-1".to_owned(), "update_policies".to_owned()),
                ("id-2".to_owned(), "reindex_search".to_owned()),
            ]
        );
        assert_eq!(
            parse_audit_rows("").expect("empty"),
            Vec::<(String, String)>::new()
        );
        assert!(parse_audit_rows("malformed-line").is_err());
    }

    #[test]
    fn restore_audit_delta_accepts_preserved_rows_plus_reindex_and_reconcile() {
        let before = vec![("id-1".to_owned(), "update_policies".to_owned())];
        let after = vec![
            ("id-1".to_owned(), "update_policies".to_owned()),
            ("id-2".to_owned(), "reindex_search".to_owned()),
            ("id-3".to_owned(), "reconcile_files".to_owned()),
        ];
        verify_operator_audit_after_restore(&before, &after)
            .expect("pre-backup rows plus reindex_search and reconcile_files pass");
    }

    #[test]
    fn restore_audit_delta_rejects_missing_modified_or_unexpected_rows() {
        let before = vec![("id-1".to_owned(), "update_policies".to_owned())];
        // Missing pre-backup row
        let missing = vec![
            ("id-2".to_owned(), "reindex_search".to_owned()),
            ("id-3".to_owned(), "reconcile_files".to_owned()),
        ];
        assert!(verify_operator_audit_after_restore(&before, &missing).is_err());

        // Modified action on pre-backup row
        let altered = vec![
            ("id-1".to_owned(), "erase_user".to_owned()),
            ("id-2".to_owned(), "reindex_search".to_owned()),
            ("id-3".to_owned(), "reconcile_files".to_owned()),
        ];
        assert!(verify_operator_audit_after_restore(&before, &altered).is_err());

        // Only one restore action present
        let partial = vec![
            ("id-1".to_owned(), "update_policies".to_owned()),
            ("id-2".to_owned(), "reindex_search".to_owned()),
        ];
        assert!(verify_operator_audit_after_restore(&before, &partial).is_err());
    }

    #[test]
    fn docker_shell_scripts_parse_cleanly_under_posix_sh_and_have_no_unquoted_apostrophe_in_param()
    {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let scripts = [
            "docker/backup.sh",
            "docker/ops.sh",
            "docker/restore.sh",
            "docker/update.sh",
            "docker/offsite.sh",
            "docker/postgres/fvoci-role.sh",
        ];
        for rel in scripts {
            let path = root.join(rel);
            let output = Command::new("sh")
                .arg("-n")
                .arg(&path)
                .output()
                .expect("running sh -n");
            assert!(
                output.status.success(),
                "{rel} failed sh -n: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let role_script =
            std::fs::read_to_string(root.join("docker/postgres/fvoci-role.sh")).expect("read");
        for (line_no, line) in role_script.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                continue;
            }
            if let Some(param) = trimmed.split("${").nth(1).and_then(|s| s.split('}').next()) {
                assert!(
                    !param.contains('\''),
                    "fvoci-role.sh:{} has an apostrophe inside ${{{param}}} (breaks shellcheck SC1011)",
                    line_no + 1
                );
            }
        }
    }
}

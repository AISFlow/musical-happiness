//! What the restored database still enforces: the role of the server and its wall, the
//! triggers that keep the PIPA ledgers, the lock of the migrations, and the privileges
//! of the trigger functions.

use anyhow::{Context as _, Result, ensure};

use super::super::super::Trial;
use super::super::super::checks::{as_the_server_role, database_role};
use crate::steps::say;

use super::psql_as_postgres;

/// The four PIPA immutable ledgers and their `BEFORE UPDATE OR DELETE` trigger names.
const PIPA_TRIGGERS: [(&str, &str); 4] = [
    ("operator_audit_log", "operator_audit_log_is_kept"),
    ("admin_privilege_log", "admin_privilege_log_is_kept"),
    ("privacy_destruction_log", "privacy_destruction_log_is_kept"),
    ("user_consent_log", "user_consent_log_is_kept"),
];

/// Lower bound on the functions of `public` after a restore: the baseline makes 52, its
/// triggers' (`CREATE FUNCTION` in `0001_baseline.sql`), and a smaller count says that
/// trigger functions were dropped or skipped. A unit test holds it close below what the
/// baseline makes.
const MIN_PUBLIC_FUNCTIONS: usize = 50;

/// Re-verifies the `fvoci` role and forced `org_wall` RLS, PIPA immutability triggers on
/// all four ledgers, `_sqlx_migrations` read-only lock, `pg_stat_statements` isolation,
/// and `public` trigger function privileges on the restored volume.
///
/// # Errors
///
/// Fails if any post-restore database role, RLS, trigger, privilege, extension, or
/// function check fails.
pub(in crate::docker::backup) fn verify_post_restore_security(trial: &Trial) -> Result<()> {
    database_role(trial)?;
    verify_pipa_triggers(trial)?;
    verify_migrations_lock(trial)?;
    verify_pg_stat_statements_and_functions(trial)?;
    say(
        "    fvoci role/RLS, all 4 PIPA triggers, _sqlx_migrations lock, pg_stat_statements and function ACLs survived restore",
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
        (
            "UPDATE privacy_destruction_log",
            "UPDATE privacy_destruction_log SET reason = 'tampered'",
        ),
        (
            "DELETE privacy_destruction_log",
            "DELETE FROM privacy_destruction_log",
        ),
        (
            "UPDATE user_consent_log",
            "UPDATE user_consent_log SET source = 'reconsent'",
        ),
        ("DELETE user_consent_log", "DELETE FROM user_consent_log"),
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
    let func_count: usize = psql_as_postgres(
        trial,
        "fvoci",
        "SELECT count(*) FROM pg_proc WHERE pronamespace = 'public'::regnamespace",
    )?
    .parse()
    .context("parsing public trigger function count")?;
    ensure!(
        func_count >= MIN_PUBLIC_FUNCTIONS,
        "expected at least {MIN_PUBLIC_FUNCTIONS} public trigger functions after restore, found {func_count}"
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
    use super::MIN_PUBLIC_FUNCTIONS;

    /// The schema a restored database is made from.
    const BASELINE: &str = "crates/store/schema/postgres/0001_baseline.sql";

    /// How far below what the baseline makes the floor may lie: a few functions may
    /// leave the baseline without a change here, and no more.
    const SLACK: usize = 4;

    #[test]
    fn the_floor_of_public_functions_stays_close_below_the_baseline() {
        let baseline = crate::workspace_root().join(BASELINE);
        let text = std::fs::read_to_string(&baseline).expect("the baseline is read");
        let made = text
            .lines()
            .filter(|line| {
                line.starts_with("CREATE FUNCTION ")
                    || line.starts_with("CREATE OR REPLACE FUNCTION ")
            })
            .count();
        assert!(
            (MIN_PUBLIC_FUNCTIONS..=MIN_PUBLIC_FUNCTIONS + SLACK).contains(&made),
            "the baseline makes {made} functions and a restore is asked for \
             {MIN_PUBLIC_FUNCTIONS}: a floor above them fails every restore, and one far \
             below them lets a restore that dropped functions pass"
        );
    }
}

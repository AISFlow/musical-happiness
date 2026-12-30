//! What the restored database still enforces: the role of the server and its wall, the
//! triggers that keep the PIPA ledgers, the lock of the migrations, and the path and the
//! privileges of the functions of `public`.

use std::str::FromStr;

use anyhow::{Result, bail, ensure};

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

/// Lower bound on the functions of `public` that the listing reads, those of the
/// extensions left out: the ones the schema makes itself (`CREATE FUNCTION` in
/// `0001_baseline.sql`). A restore is held to the names that were there before the
/// backup, one by one; the floor holds the listing itself, which would be equal before
/// and after if it read next to nothing. A unit test holds it close below what the
/// baseline makes.
const MIN_PUBLIC_FUNCTIONS: usize = 50;

/// The functions of `public` that run as their owner (`SECURITY DEFINER`) on purpose: the
/// searches of papers and of workspaces, and the seeding of a paper. They read as the
/// owner of the tables, whom the wall does not hold, and keep to the organization of
/// `fvoci.org` themselves, so the role of the server alone may call them. A unit test
/// holds the list to the baseline.
const SEARCH_HELPERS: [&str; 10] = [
    "paper_search_items_fts",
    "paper_search_items_trgm",
    "paper_search_pages_fts",
    "paper_search_pages_nearest",
    "paper_search_pages_trgm",
    "paper_search_similar",
    "paper_seed_pending",
    "workspace_search_fts",
    "workspace_search_nearest",
    "workspace_search_trgm",
];

/// The role the server connects as, which alone may call the [`SEARCH_HELPERS`].
const SERVER_ROLE: &str = "fvoci";

/// Every function of `public` that no extension brought, a line each: its name, whether
/// it runs on `public, pg_temp` whatever path its caller has, whether it runs as its
/// owner, and the roles besides its owner that may execute it (`PUBLIC` for everyone),
/// separated by commas. The functions of `pg_trgm`, `btree_gin` and `vector` are in
/// `public` as well, several times as many, with no path of their own and for everyone:
/// they are the extensions' to keep, and counted they would hide a schema that lost its
/// own.
const PUBLIC_FUNCTIONS: &str = "SELECT p.proname, \
     'search_path=public, pg_temp' = ANY(COALESCE(p.proconfig, ARRAY[]::text[])), \
     p.prosecdef, \
     array_to_string(ARRAY( \
         SELECT DISTINCT CASE WHEN a.grantee = 0 THEN 'PUBLIC' \
                              ELSE a.grantee::regrole::text END \
         FROM aclexplode(COALESCE(p.proacl, acldefault('f', p.proowner))) AS a \
         WHERE a.grantee <> p.proowner AND a.privilege_type = 'EXECUTE' ORDER BY 1), ',') \
     FROM pg_proc AS p \
     WHERE p.pronamespace = 'public'::regnamespace \
       AND NOT EXISTS (SELECT 1 FROM pg_depend AS d \
                       WHERE d.classid = 'pg_proc'::regclass AND d.objid = p.oid \
                         AND d.deptype = 'e') \
     ORDER BY 1";

/// The functions of `public` that no extension brought, as the catalog lists them now
/// ([`PUBLIC_FUNCTIONS`]): read before the backup, they are what a restore has to bring
/// back, name by name.
///
/// # Errors
///
/// Fails if `psql` fails or a line is not one of the listing.
pub(in crate::docker::backup) fn public_functions(trial: &Trial) -> Result<Vec<PublicFunction>> {
    psql_as_postgres(trial, "fvoci", PUBLIC_FUNCTIONS)?
        .lines()
        .map(str::parse)
        .collect()
}

/// Re-verifies the `fvoci` role and forced `org_wall` RLS, PIPA immutability triggers on
/// all four ledgers, `_sqlx_migrations` read-only lock, `pg_stat_statements` isolation,
/// and, on the restored volume, the public schema functions: the names that
/// `functions_before` had before the backup, their path and their privileges.
///
/// # Errors
///
/// Fails if any post-restore database role, RLS, trigger, privilege, extension, or
/// function check fails.
pub(in crate::docker::backup) fn verify_post_restore_security(
    trial: &Trial,
    functions_before: &[PublicFunction],
) -> Result<()> {
    database_role(trial)?;
    verify_pipa_triggers(trial)?;
    verify_migrations_lock(trial)?;
    verify_pg_stat_statements(trial)?;
    check_public_functions(functions_before, &public_functions(trial)?)?;
    say(
        "    fvoci role/RLS, all 4 PIPA triggers, _sqlx_migrations lock, pg_stat_statements and public schema function ACLs survived restore",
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

fn verify_pg_stat_statements(trial: &Trial) -> Result<()> {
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
    Ok(())
}

/// A function of `public` that no extension brought, as the catalog of the restored
/// database has it: a line of [`PUBLIC_FUNCTIONS`].
#[derive(Debug, PartialEq, Eq)]
pub(in crate::docker::backup) struct PublicFunction {
    name: String,
    /// Whether it runs on `public, pg_temp`, whatever path its caller has.
    pinned: bool,
    /// Whether it runs as its owner (`SECURITY DEFINER`), not as whoever calls it.
    definer: bool,
    /// The roles besides its owner that may execute it, `PUBLIC` among them.
    callers: Vec<String>,
}

impl FromStr for PublicFunction {
    type Err = anyhow::Error;

    fn from_str(line: &str) -> Result<Self> {
        let flag = |field: &str| match field {
            "t" => Ok(true),
            "f" => Ok(false),
            other => bail!("{other:?} is neither t nor f in the line {line:?}"),
        };
        let fields: Vec<&str> = line.splitn(4, '|').collect();
        let [name, pinned, definer, callers] = fields[..] else {
            bail!("a function of public is listed as {line:?}, not as name|t|f|roles");
        };
        ensure!(
            !name.is_empty(),
            "a function of public has no name: {line:?}"
        );
        Ok(Self {
            name: name.to_owned(),
            pinned: flag(pinned)?,
            definer: flag(definer)?,
            callers: callers
                .split(',')
                .filter(|role| !role.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

impl PublicFunction {
    /// What the function must not be after a restore, and is: without its path, for
    /// everyone, and, as it is a search helper or not, anything but run as its owner
    /// for the role of the server alone, or anything but run as its caller for its
    /// owner alone.
    fn faults(&self) -> Vec<String> {
        const EVERYONE: &str = "PUBLIC";
        let mut faults = Vec::new();
        if !self.pinned {
            faults.push("is not pinned to search_path=public, pg_temp".to_owned());
        }
        if self.callers.iter().any(|role| role == EVERYONE) {
            faults.push(format!("may be executed by {EVERYONE}"));
        }
        let roles: Vec<&str> = self
            .callers
            .iter()
            .map(String::as_str)
            .filter(|role| *role != EVERYONE)
            .collect();
        let named = roles.join(", ");
        if SEARCH_HELPERS.contains(&self.name.as_str()) {
            if !self.definer {
                faults.push("is a search helper that no longer runs as its owner".to_owned());
            }
            if roles != [SERVER_ROLE] {
                faults.push(format!(
                    "is a search helper for [{named}], not for {SERVER_ROLE} alone"
                ));
            }
        } else {
            if self.definer {
                faults.push("runs as its owner (SECURITY DEFINER)".to_owned());
            }
            if !roles.is_empty() {
                faults.push(format!("may be executed by [{named}] besides its owner"));
            }
        }
        faults
    }
}

/// Holds the functions listed after the restore to the names listed before the backup:
/// none missing and none more, a name as many times as it was listed.
///
/// # Errors
///
/// Fails if the two listings do not have the same names.
fn check_same_names(before: &[PublicFunction], restored: &[PublicFunction]) -> Result<()> {
    fn names_of(functions: &[PublicFunction]) -> Vec<&str> {
        let mut names: Vec<&str> = (functions.iter())
            .map(|function| function.name.as_str())
            .collect();
        names.sort_unstable();
        names
    }
    /// The names of `one` that `other` has not, each once.
    fn only_in(one: &[&str], other: &[&str]) -> String {
        let mut names: Vec<&str> = (one.iter().copied())
            .filter(|name| !other.contains(name))
            .collect();
        names.dedup();
        names.join(", ")
    }
    let (before, restored) = (names_of(before), names_of(restored));
    ensure!(
        before == restored,
        "the public schema functions are not the same after restore ({} before the backup, \
         {} after): missing [{}], not there before [{}]",
        before.len(),
        restored.len(),
        only_in(&before, &restored),
        only_in(&restored, &before)
    );
    Ok(())
}

/// Holds the functions that the catalog lists after the restore ([`PUBLIC_FUNCTIONS`])
/// to what they were: the names of `before`, listed before the backup
/// ([`check_same_names`]), at least [`MIN_PUBLIC_FUNCTIONS`] of them, every one of the
/// [`SEARCH_HELPERS`] among them, and none with a fault ([`PublicFunction::faults`]).
///
/// # Errors
///
/// Fails if the functions are not what they were.
fn check_public_functions(before: &[PublicFunction], functions: &[PublicFunction]) -> Result<()> {
    check_same_names(before, functions)?;
    ensure!(
        functions.len() >= MIN_PUBLIC_FUNCTIONS,
        "expected at least {MIN_PUBLIC_FUNCTIONS} public schema functions after restore, found {}",
        functions.len()
    );
    let missing: Vec<&str> = SEARCH_HELPERS
        .into_iter()
        .filter(|helper| !functions.iter().any(|function| function.name == *helper))
        .collect();
    ensure!(
        missing.is_empty(),
        "public schema search helpers are missing after restore: {}",
        missing.join(", ")
    );
    let faults: Vec<String> = functions
        .iter()
        .flat_map(|function| {
            function
                .faults()
                .into_iter()
                .map(move |fault| format!("{} {fault}", function.name))
        })
        .collect();
    ensure!(
        faults.is_empty(),
        "public schema functions lost search_path, SECURITY DEFINER or EXECUTE isolation after restore: {}",
        faults.join("; ")
    );
    Ok(())
}

#[cfg(test)]
mod tests;

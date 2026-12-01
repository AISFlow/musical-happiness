//! What the catalog of a PostgreSQL database says the server may do, read where
//! PostgreSQL keeps it rather than trusted to the baseline's text: the role it connects
//! as has no power past its grants; the functions of the schema run on a path of their
//! own and are called by their owner alone; the record of the migrations is written by
//! its owner alone, whoever else the tables are given to; every organization's table
//! is behind the wall, for what it reads and what it writes alike; the tables written
//! and emptied the most are vacuumed sooner; and a transaction of the store gives up
//! waiting for a lock, and is ended when it stands open with nothing under way. SQLite
//! has none of these: each test returns on it.

use std::path::PathBuf;

use fvoci_store::DbType;
use fvoci_store::Store;
use fvoci_store::testing::{ORG_TABLES, TableOwner, TestDatabase};
use sqlx::postgres::PgConnection;

use crate::common;

/// The role a connection is, with whether it is a superuser, passes the policies of
/// row-level security, makes roles, makes databases, and streams the server's changes.
type Powers = (String, bool, bool, bool, bool, bool);

/// The role the tests connect as, as the server's own is (`fvoci` of
/// docker/compose.yaml): none of the powers that would take it past its grants or out
/// of the database.
#[tokio::test]
async fn the_role_of_the_server_has_no_power_past_its_grants() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let test = common::setup().await;
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    let (role, superuser, bypass, create_role, create_db, replication): Powers = sqlx::query_as(
        "SELECT rolname::text, rolsuper, rolbypassrls, rolcreaterole, rolcreatedb, \
         rolreplication FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(&mut conn)
    .await
    .expect("the role is in the catalog");
    assert_eq!(
        (superuser, bypass, create_role, create_db, replication),
        (false, false, false, false, false),
        "{role}: no superuser, BYPASSRLS, CREATEROLE, CREATEDB or REPLICATION"
    );
    test.teardown().await;
}

/// A function of the schema, as the catalog has it: its name, its settings, whether it
/// runs as its owner (`SECURITY DEFINER`), and whether PUBLIC may call it.
type Function = (String, Option<Vec<String>>, bool, bool);

/// Every function of the schema (the triggers'; none an extension brought) runs on the
/// path of the schema it was made in and then `pg_temp`, whatever path its caller has,
/// runs as whoever fired it, and is called by its owner alone: PUBLIC may not.
#[tokio::test]
async fn every_function_of_the_schema_keeps_its_path_and_is_its_owners_alone() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let test = common::setup().await;
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    let pinned: String =
        sqlx::query_scalar("SELECT format('search_path=%I, pg_temp', current_schema())")
            .fetch_one(&mut conn)
            .await
            .expect("the schema is named");
    let functions: Vec<Function> = sqlx::query_as(
        "SELECT p.proname::text, p.proconfig, p.prosecdef, \
         has_function_privilege('public', p.oid, 'EXECUTE') FROM pg_proc AS p \
         WHERE p.pronamespace = (SELECT oid FROM pg_namespace WHERE nspname = current_schema()) \
         AND NOT EXISTS (SELECT 1 FROM pg_depend AS d WHERE d.classid = 'pg_proc'::regclass \
         AND d.objid = p.oid AND d.deptype = 'e') ORDER BY 1",
    )
    .fetch_all(&mut conn)
    .await
    .expect("the functions are read");
    assert!(
        functions.len() >= 9,
        "the triggers' functions: {functions:?}"
    );
    for (name, settings, definer, public) in functions {
        let settings = settings.unwrap_or_default();
        assert!(
            settings.contains(&pinned),
            "{name}: keeps {pinned}, has {settings:?}"
        );
        assert!(!definer, "{name}: runs as whoever fired it");
        assert!(!public, "{name}: PUBLIC may not call it");
    }
    test.teardown().await;
}

/// The record of the migrations, in a database whose tables another role owns and
/// gives to the role the tests connect as by default privileges, as the superuser of
/// docker/compose.yaml gives them to `fvoci`: the record is made by the migrator
/// before the baseline, so that role was given it too. Once the owner migrated, the
/// role reads it, and neither it nor PUBLIC nor any role but the owner writes it.
#[tokio::test]
async fn the_record_of_the_migrations_is_written_by_its_owner_alone() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("store-tests");
    for owner in [TableOwner::Superuser, TableOwner::Role] {
        let database = TestDatabase::create_owned_apart(&directory, owner).await;
        let owners = Store::connect(database.db_type(), database.owner_database_connection())
            .await
            .expect("the owner brings the schema up to date");
        owners.close().await;
        let mut conn = common::connect_past_the_store(database.database_connection()).await;
        assert_eq!(
            record_privileges(&mut conn).await,
            (true, false, false, false, false),
            "{owner:?}: the role reads the record, and writes none of it"
        );
        let writers: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT CASE WHEN a.grantee = 0 THEN 'PUBLIC' ELSE a.grantee::regrole::text END \
             FROM pg_class AS c CROSS JOIN LATERAL aclexplode(c.relacl) AS a \
             WHERE c.oid = to_regclass('_sqlx_migrations') AND a.grantee <> c.relowner \
             AND a.privilege_type IN ('INSERT', 'UPDATE', 'DELETE', 'TRUNCATE')",
        )
        .fetch_all(&mut conn)
        .await
        .expect("the grants of the record are read");
        assert_eq!(
            writers,
            Vec::<String>::new(),
            "{owner:?}: none but the owner writes"
        );
        let refused = sqlx::query("DELETE FROM _sqlx_migrations")
            .execute(&mut conn)
            .await
            .expect_err("the role's removal of the record is refused");
        let code = refused
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code);
        assert_eq!(code.as_deref(), Some("42501"), "{owner:?}: {refused}");
        drop(conn);
        database.remove().await;
    }
}

/// What the role of `conn` may do with the record of the migrations: SELECT, INSERT,
/// UPDATE, DELETE and TRUNCATE.
async fn record_privileges(conn: &mut PgConnection) -> (bool, bool, bool, bool, bool) {
    sqlx::query_as(
        "SELECT has_table_privilege('_sqlx_migrations', 'SELECT'), \
         has_table_privilege('_sqlx_migrations', 'INSERT'), \
         has_table_privilege('_sqlx_migrations', 'UPDATE'), \
         has_table_privilege('_sqlx_migrations', 'DELETE'), \
         has_table_privilege('_sqlx_migrations', 'TRUNCATE')",
    )
    .fetch_one(conn)
    .await
    .expect("the privileges are read")
}

/// Every organization's table has its row-level security enabled and forced on its
/// owner, and the policy `org_wall`, for every command and permissive, that holds the
/// rows a statement writes to what it lets be read: no check of its own, or one that is
/// the condition. `tenancy_tables.rs` holds what that condition is.
#[tokio::test]
async fn every_organizations_table_holds_what_it_writes_to_what_it_reads() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let test = common::setup().await;
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    for table in ORG_TABLES {
        let (enabled, forced, walled): (bool, bool, bool) = sqlx::query_as(
            "SELECT c.relrowsecurity, c.relforcerowsecurity, EXISTS (SELECT 1 FROM pg_policy AS p \
             WHERE p.polrelid = c.oid AND p.polname = 'org_wall' AND p.polcmd = '*' \
             AND p.polpermissive AND p.polqual IS NOT NULL AND (p.polwithcheck IS NULL \
             OR pg_get_expr(p.polwithcheck, p.polrelid) = pg_get_expr(p.polqual, p.polrelid))) \
             FROM pg_class AS c WHERE c.oid = to_regclass($1)",
        )
        .bind(table)
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|error| panic!("{table} is in the catalog: {error}"));
        assert!(enabled && forced, "{table}: row-level security, forced");
        assert!(walled, "{table}: org_wall checks what it lets be read");
    }
    test.teardown().await;
}

/// The tables whose rows are written and emptied the most: the queues of what to tell
/// and to index, the log of a body's updates, the sessions, the objects to doom.
const CHURNED: [&str; 5] = [
    "body_updates",
    "loose_objects",
    "notification_outbox",
    "search_outbox",
    "sessions",
];

/// Each table of [`CHURNED`] is vacuumed and analyzed after a fiftieth of its rows
/// changed, and keeps a tenth of each page for a row's next version.
#[tokio::test]
async fn the_most_churned_tables_are_vacuumed_sooner() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let test = common::setup().await;
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    for table in CHURNED {
        let options: Option<Vec<String>> =
            sqlx::query_scalar("SELECT reloptions FROM pg_class WHERE oid = to_regclass($1)")
                .bind(table)
                .fetch_one(&mut conn)
                .await
                .unwrap_or_else(|error| panic!("{table} is in the catalog: {error}"));
        let mut options = options.unwrap_or_default();
        options.sort();
        assert_eq!(
            options,
            [
                "autovacuum_analyze_scale_factor=0.02",
                "autovacuum_vacuum_scale_factor=0.02",
                "fillfactor=90",
            ],
            "{table}"
        );
    }
    test.teardown().await;
}

/// A transaction of the store waits 10 seconds at most for a lock, and is ended when
/// it stands open a minute with nothing under way: set with its `BEGIN`, for itself
/// alone.
#[tokio::test]
async fn a_transaction_of_the_store_gives_up_on_a_lock_and_on_an_idle_wait() {
    if common::db_type() != DbType::Postgres {
        return;
    }
    let test = common::setup().await;
    let limits = test
        .system()
        .texts_unchecked(
            "SELECT current_setting('lock_timeout') || ' ' || \
             current_setting('idle_in_transaction_session_timeout')",
        )
        .await
        .expect("the settings are read");
    assert_eq!(limits, ["10s 1min"], "in a transaction of the store");
    test.teardown().await;
}

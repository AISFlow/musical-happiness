//! A server that connects as a role that does not own the tables: their owner (the
//! database's administrator, a superuser or not) brings the schema up to date, and the
//! server's role only uses the tables. It opens a schema that is up to date without a
//! statement that changes it, refuses one that is behind, and cannot turn the wall
//! between organizations off.

use fvoci_store::testing::{Administrator, TestDatabase};
use fvoci_store::{SYSTEM_ORG_ID, Store, StoreError};

use crate::common;

async fn administered_apart(administrator: Administrator) -> TestDatabase {
    TestDatabase::create_administered_apart(administrator).await
}

/// The owner migrates, and the server's role opens and uses the tables it brought.
async fn a_role_that_does_not_own_the_tables_uses_them(administrator: Administrator) {
    let database = administered_apart(administrator).await;
    let administrator_store = Store::connect(database.administrator_database_connection())
        .await
        .expect("the owner brings the schema up to date");
    if administrator == Administrator::Role {
        assert_eq!(
            administrator_store
                .role_past_the_wall()
                .await
                .expect("the role is read"),
            None,
            "an owner that is no superuser migrated under the forced policies"
        );
    }
    // The rows every database starts with went in past the wall the tables force on
    // their owner too.
    assert_eq!(
        administrator_store
            .system()
            .texts_unchecked("SELECT CAST(id AS TEXT) FROM organizations WHERE is_system")
            .await
            .expect("the organizations are read"),
        [SYSTEM_ORG_ID],
        "{administrator:?}: the system's organization is there"
    );
    // pgvector's `vector` is part of the schema on every major: an image without it
    // refuses the baseline (`test-services.sh stock-18`), never runs without it.
    assert_eq!(
        administrator_store
            .system()
            .texts_unchecked("SELECT extname::text FROM pg_extension WHERE extname = 'vector'")
            .await
            .expect("the extensions are read"),
        ["vector"],
        "{administrator:?}: the schema has the extension vector"
    );
    administrator_store.close().await;

    let store = Store::connect(database.database_connection())
        .await
        .expect("the server's role opens the schema as it is");
    let (org_id, workspace_id) = common::organization(&store, "apart").await;
    let store = store.for_org(&org_id).expect("an identifier");
    let user_id = common::user(&store, "someone").await;
    let boards = common::create_test_boards(&store, &workspace_id, &user_id, 2).await;
    assert_eq!(boards.len(), 2, "the role writes rows");
    store.close().await;
    database.remove().await;
}

#[tokio::test]
async fn a_role_that_does_not_own_the_tables_uses_what_a_superuser_migrated() {
    a_role_that_does_not_own_the_tables_uses_them(Administrator::Superuser).await;
}

#[tokio::test]
async fn a_role_that_does_not_own_the_tables_uses_what_an_administrator_held_by_the_wall_migrated()
{
    a_role_that_does_not_own_the_tables_uses_them(Administrator::Role).await;
}

/// A record that is not this build's (a newer server's migration) is refused to a role
/// that does not own the tables with the reason, not as a schema to bring up to date.
#[tokio::test]
async fn a_role_that_does_not_own_the_tables_is_told_why_a_record_is_not_this_builds() {
    let database = administered_apart(Administrator::Superuser).await;
    Store::connect(database.administrator_database_connection())
        .await
        .expect("the owner brings the schema up to date")
        .close()
        .await;
    common::execute_raw(
        database.administrator_database_connection(),
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, \
         execution_time) VALUES (999999, 'newer', true, '\\x00', 0)",
    )
    .await;
    let refused = Store::connect(database.database_connection())
        .await
        .expect_err("a newer server's record is refused");
    assert!(
        matches!(&refused, StoreError::SchemaNotOwned { reason, .. }
            if reason.contains("newer server")),
        "{refused}"
    );
    database.remove().await;
}

/// An empty schema that the server's role may not make tables in is refused the same
/// way: the owner makes them.
#[tokio::test]
async fn a_role_that_may_not_make_tables_refuses_an_empty_schema() {
    let database = administered_apart(Administrator::Superuser).await;
    let refused = Store::connect(database.database_connection())
        .await
        .expect_err("nothing is made as the server's role");
    assert!(
        matches!(refused, StoreError::SchemaNotOwned { .. }),
        "{refused}"
    );
    database.remove().await;
}

/// A table the server's role was not granted, as one a migration made before the
/// default privileges were set, is named at the start rather than failing requests.
#[tokio::test]
async fn a_role_that_was_not_granted_a_table_is_told_which() {
    let database = administered_apart(Administrator::Superuser).await;
    Store::connect(database.administrator_database_connection())
        .await
        .expect("the owner brings the schema up to date")
        .close()
        .await;
    common::execute_raw(
        database.administrator_database_connection(),
        "DO $$ DECLARE grantee text; BEGIN \
           FOR grantee IN SELECT DISTINCT g.grantee FROM information_schema.role_table_grants g \
             WHERE g.table_schema = current_schema() AND g.table_name = 'blocks' \
             AND g.grantee <> current_user LOOP \
             EXECUTE format('REVOKE DELETE ON blocks FROM %I', grantee); \
           END LOOP; END $$",
    )
    .await;
    let refused = Store::connect(database.database_connection())
        .await
        .expect_err("a table the role may not write is refused");
    let said = refused.to_string();
    assert!(said.contains("blocks") && said.contains("grant"), "{said}");
    database.remove().await;
}

/// What the owner of the tables may do to the wall, the server's role may not: a server
/// that is broken into cannot let one organization read another's rows.
#[tokio::test]
async fn a_role_that_does_not_own_the_tables_cannot_turn_the_wall_off() {
    let database = administered_apart(Administrator::Superuser).await;
    let administrator_store = Store::connect(database.administrator_database_connection())
        .await
        .expect("the owner brings the schema up to date");
    administrator_store.close().await;

    for statement in [
        "ALTER TABLE blocks NO FORCE ROW LEVEL SECURITY",
        "ALTER TABLE blocks DISABLE ROW LEVEL SECURITY",
        "DROP POLICY org_wall ON blocks",
        "CREATE POLICY open_wall ON blocks USING (true)",
        "DROP TABLE blocks",
        "CREATE TABLE intruder (id integer)",
    ] {
        let refused = common::try_execute_raw(database.database_connection(), statement)
            .await
            .expect_err(statement);
        let said = refused.to_string();
        assert!(
            said.contains("must be owner") || said.contains("permission denied"),
            "{statement}: {said}"
        );
    }
    database.remove().await;
}

/// The search functions run as their owner. One that is neither a superuser nor
/// `BYPASSRLS`, as the master user of a managed database is, is held by the policies,
/// under which the functions' indexes go unused: the store tells it, and the server warns.
#[tokio::test]
async fn the_owner_of_the_search_functions_is_told_when_the_policies_hold_it() {
    for (administrator, held) in [
        (Administrator::Superuser, false),
        (Administrator::Role, true),
    ] {
        let database = administered_apart(administrator).await;
        let administrator_store = Store::connect(database.administrator_database_connection())
            .await
            .expect("the owner brings the schema up to date");
        administrator_store.close().await;
        let store = Store::connect(database.database_connection())
            .await
            .expect("the server's role opens the schema");
        let told = store
            .paper_search_owner_under_the_wall()
            .await
            .expect("the owner is read");
        assert_eq!(told.is_some(), held, "{administrator:?}: told {told:?}");
        store.close().await;
        database.remove().await;
    }
}

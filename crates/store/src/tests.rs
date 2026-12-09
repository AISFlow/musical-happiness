//! The tests of the store's entry point: what a transaction begins with, and what names
//! an organization.

use super::*;

#[test]
fn a_transaction_begins_by_saying_whose_rows_it_reaches() {
    let limits = "set_config('lock_timeout', '60000ms', true), set_config('idle_in_transaction_session_timeout', '60000ms', true)";
    for (tenant, org, sys) in [
        (Tenant::Unset, "", "off"),
        (
            Tenant::org("01890000-0000-7000-8000-000000000001").expect("id"),
            "01890000-0000-7000-8000-000000000001",
            "off",
        ),
        (Tenant::System, "", "on"),
    ] {
        assert_eq!(
            tenant.begin_on_postgres().0,
            format!(
                "BEGIN; SELECT set_config('fvoci.org', '{org}', true), set_config('fvoci.system', '{sys}', true), {limits}"
            )
        );
    }
    assert_eq!(
        Tenant::System.begin_read_snapshot_on_postgres().0,
        format!(
            "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY; SELECT set_config('fvoci.org', '', true), set_config('fvoci.system', 'on', true), {limits}"
        ),
        "a snapshot is held to the same limits"
    );
}

#[test]
fn only_an_identifier_names_an_organization() {
    for text in [
        "",
        "o1",
        "00000000-0000-0000-0000-000000000000",
        "'; DROP TABLE boards; --",
    ] {
        assert!(
            matches!(Tenant::org(text), Err(StoreError::InvalidId(_))),
            "{text:?}"
        );
    }
}

//! A name that two conditional imports bind to two paths.

use super::broken;

/// The tests of the child may name the writer of collections, and only that: where a
/// name reads as both it and the store, the store is still refused. Before, the first
/// reading was chosen, found allowed, and the store went unreported.
#[test]
fn a_test_exception_is_applied_before_the_first_broken_reading_is_chosen() {
    let uses = "#[cfg(unix)]\nuse crate::fixtures as selected;\n\
                #[cfg(not(unix))]\nuse fvoci_store as selected;\n\
                fn f() { let _ = selected::base(); }\n";
    let found = broken("fvoci_anki_collection::child::read::tests", uses);
    assert!(
        found.contains(&"anki_child>store fvoci_store::base".to_owned()),
        "{found:?}"
    );
    assert!(
        found.iter().all(|one| !one.contains(">anki_fixtures ")),
        "{found:?}"
    );
}

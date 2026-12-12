//! The one statement of the store that removes an organization: read as `super` reads
//! the sources.

use std::path::Path;

use super::rust_sources;

/// An organization's row is deleted by one statement of the store, in
/// `org_erasure::remove_organization`, which takes the hold for removal that only
/// `org_erasure::hold_for_removal` makes: so whatever removes an organization takes the
/// turn of its blobs alone first, and waits for the blobs being committed into it. A
/// second statement would need no such hold, and fails here.
#[test]
fn an_organization_is_removed_in_one_place() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&sources, &mut files);
    assert!(files.len() > 50, "the sources are found: {}", files.len());
    let mut removing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        let times = text.matches("DELETE FROM organizations").count();
        if times > 0 {
            let name = file
                .strip_prefix(&sources)
                .expect("under the store's sources")
                .to_string_lossy()
                .replace('\\', "/");
            removing.push((name, times));
        }
    }
    assert_eq!(
        removing,
        [("org_erasure.rs".to_owned(), 1)],
        "the files that delete an organization's row, and how many times each does"
    );
}

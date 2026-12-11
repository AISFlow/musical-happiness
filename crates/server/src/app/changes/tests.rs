//! A block's change is told of in one place, read of the sources.

use std::collections::BTreeSet;
use std::path::Path;

/// The files under `src/` that name `call` followed by its arguments: where it is
/// defined, and where it is called.
fn files_calling(call: &str) -> BTreeSet<String> {
    let source_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = BTreeSet::new();
    let mut pending = vec![source_root.clone()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).expect("the directory is read") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let source = std::fs::read_to_string(&path).expect("the source is read");
                if source.contains(&format!("{call}(")) {
                    let relative = path.strip_prefix(&source_root).expect("under src");
                    found.insert(relative.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
    found
}

#[test]
fn blocks_are_broadcast_by_changes_alone() {
    assert_eq!(
        files_calling("broadcast_block_change"),
        BTreeSet::from(["app/changes.rs".to_owned(), "realtime.rs".to_owned()]),
        "a block's change is told by `App::tell` (app/changes.rs)"
    );
}

/// The client of the webhooks is made once, by the server, and only through the one
/// guard of outbound requests (`egress::guarded_client_with`): nothing builds a client
/// to an endpoint's address that skips it. The reader's fetcher and the client of an
/// organization's own embedding service, the others to addresses people name, are
/// built through it too.
#[test]
fn the_webhook_client_is_built_through_the_guard_alone() {
    assert_eq!(
        files_calling("WebhookClient::new"),
        BTreeSet::from(["app/assembly.rs".to_owned()]),
    );
    assert_eq!(
        files_calling("guarded_client_with"),
        BTreeSet::from([
            "ai/openai.rs".to_owned(),
            "app/bookmarks.rs".to_owned(),
            "app/reader/fetch.rs".to_owned(),
            "egress.rs".to_owned(),
            "search/embed.rs".to_owned(),
            "webhook.rs".to_owned(),
        ]),
    );
}

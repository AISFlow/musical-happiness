//! The files that may reach past the wall between organizations: the sources are read,
//! and those that ask for the system's reach, name an organization for a handle, or
//! connect as a superuser are the few listed here.

use std::path::Path;

/// The Rust files below a directory.
pub(crate) fn rust_sources(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("a source directory") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The lines of a source file that are compiled into a server: all but its comments
/// and the unit tests it holds, an inline `#[cfg(test)] mod tests { ... }` from its
/// first line to the `}` that closes it, as far from the margin as its `mod`.
///
/// What follows such a module is read again, and a `mod tests;` ends nothing: it names
/// the tests of a file of their own, and the rest of this file is the server's. A
/// `mod tests` that no `#[cfg(...test...)]` stands right above is compiled into the
/// server, and read.
fn compiled_lines(text: &str) -> impl Iterator<Item = &str> {
    // The line that closes the inline tests being passed over, and whether the line
    // before this one says that what it stands above is compiled for tests alone.
    let mut closing: Option<String> = None;
    let mut for_tests = false;
    text.lines().filter(move |line| {
        if let Some(end) = &closing {
            if line.trim_end() == end {
                closing = None;
            }
            return false;
        }
        let code = line.trim_start();
        let opens_tests = for_tests && code.starts_with("mod tests") && code.ends_with('{');
        for_tests = code.starts_with("#[cfg(") && code.contains("test");
        if opens_tests {
            let margin = &line[..line.len() - code.len()];
            closing = Some(format!("{margin}}}"));
        }
        !opens_tests && !code.starts_with("//")
    })
}

/// The files that may ask for the system's reach, by which a handle reaches the rows of
/// every organization: the store itself, the directory (and the two reads of it that a
/// transaction of one organization makes of all, each named for what it asks:
/// `directory/every_organization.rs`), the records of the server's
/// operator in each organization of a person, the deleting of a person's account (whose
/// memberships are of several organizations), and the one function of the server that its housekeeping works through;
/// the revisions of the cached checks, which name it to tell what its writes move;
/// what a person was told (`notifications.rs`, and its sorting as an inbox,
/// `notification_triage.rs`), which is theirs in whichever organization it was made, of
/// those their session opens; and a person's time entries (`time_entries.rs`), where one
/// active timer per account spans organizations and every statement names the person and
/// excludes closed organizations, never touching another user's rows.
/// Asked by the handle or by the setting of a transaction alike. Anywhere else, a
/// request would be let past the wall it is there to be held by. (The system
/// organization, which holds the built-in templates, is an
/// organization like another to the wall: `Tenant::org(SYSTEM_ORG_ID)` is not this.)
#[test]
fn the_systems_reach_is_asked_for_in_few_places() {
    const ALLOWED: [&str; 15] = [
        "store/src/lib.rs",
        "store/src/db.rs",
        "store/src/api_tokens.rs",
        "store/src/notifications.rs",
        "store/src/notification_triage.rs",
        "store/src/time_entries.rs",
        "store/src/account_deletion.rs",
        "store/src/account_erasure.rs",
        "store/src/directory.rs",
        "store/src/directory/every_organization.rs",
        "store/src/directory/sign_in.rs",
        "store/src/operator_records.rs",
        "store/src/signups.rs",
        "store/src/visibility.rs",
        "server/src/app/housekeeping.rs",
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory");
    let mut files = Vec::new();
    for source in ["store/src", "server/src"] {
        rust_sources(&crates.join(source), &mut files);
    }
    assert!(files.len() > 50, "the sources are found: {}", files.len());
    let mut asking = Vec::new();
    for file in files {
        let name = file
            .strip_prefix(crates)
            .expect("under the crates directory")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).expect("a source file");
        // A file's unit tests are compiled into no server; an item that is
        // `#[cfg(test)]` alone among the rest is still read.
        let asks = compiled_lines(&text).any(asks_for_the_systems_reach);
        // The test support is compiled into no server.
        if asks && name != "store/src/testing.rs" {
            asking.push(name);
        }
    }
    asking.sort();
    let mut allowed = ALLOWED.map(str::to_owned).to_vec();
    allowed.sort();
    assert_eq!(asking, allowed, "the files that ask for the system's reach");
}

/// Whether a line of code asks for the system's reach: by the variant, also where it is
/// imported by its bare name, by the method, however it is called, by the setting, by
/// its name or by the constant that holds it, and by the opening of a transaction's
/// wall (`directory::open_wall`), which sets it for whoever calls.
fn asks_for_the_systems_reach(line: &str) -> bool {
    line.contains("Tenant::System")
        || (line.contains("Tenant::{") && line.contains("System"))
        || line.contains(".system()")
        || line.contains("::system(")
        || line.contains("fvoci.system")
        || line.contains("SYSTEM_SETTING")
        || line.contains("open_wall(")
}

/// Each of the ways of asking for the system's reach is found on its own (no line here
/// is found by another of them), and the system organization is not the system's reach.
#[test]
fn every_way_of_asking_for_the_systems_reach_is_found() {
    for line in [
        "    let tenant = Tenant::System;",
        "use crate::db::Tenant::{Org, System};",
        "        self.system().begin().await?",
        "    let scope = Scope::system(conn);",
        "    \"SELECT set_config('fvoci.system', 'on', true)\"",
        "    sql.push(SYSTEM_SETTING);",
        "    let wall = directory::open_wall(scope).await?;",
    ] {
        assert!(asks_for_the_systems_reach(line), "{line}");
    }
    assert!(!asks_for_the_systems_reach("Tenant::org(SYSTEM_ORG_ID)"));
}

/// What is read of a file goes on past the tests it names or holds: the server's code
/// that follows a `mod tests;` or the end of an inline `mod tests` asks for the system's
/// reach as any other does, and so does a `mod tests` that is compiled into the server.
#[test]
fn what_follows_the_tests_of_a_file_is_read() {
    let declared = [
        "#[cfg(test)]",
        "mod tests;",
        "",
        "fn reach(store: &Store) -> Store {",
        "    store.system()",
        "}",
    ]
    .join("\n");
    assert!(
        compiled_lines(&declared).any(asks_for_the_systems_reach),
        "the code after a `mod tests;`"
    );
    let inline = [
        "fn before() {}",
        "",
        "#[cfg(test)]",
        "mod tests {",
        "    const ONE: Tenant = Tenant::System;",
        "",
        "    fn helper() {",
        "    }",
        "}",
        "",
        "// store.system()",
        "fn after(store: &Store) -> Store {",
        "    store.system()",
        "}",
    ]
    .join("\n");
    assert_eq!(
        compiled_lines(&inline).collect::<Vec<_>>(),
        [
            "fn before() {}",
            "",
            "#[cfg(test)]",
            "",
            "fn after(store: &Store) -> Store {",
            "    store.system()",
            "}",
        ],
        "all but the comments and the inline tests"
    );
    let nested = [
        "mod inner {",
        "    #[cfg(all(test, debug_assertions))]",
        "    mod tests {",
        "        fn helper() {",
        "        }",
        "    }",
        "",
        "    fn after() {}",
        "}",
    ]
    .join("\n");
    assert_eq!(
        compiled_lines(&nested).collect::<Vec<_>>(),
        [
            "mod inner {",
            "    #[cfg(all(test, debug_assertions))]",
            "",
            "    fn after() {}",
            "}",
        ],
        "a module ends where its own brace closes"
    );
    let compiled = [
        "mod tests {",
        "    const ONE: Tenant = Tenant::System;",
        "}",
    ]
    .join("\n");
    assert!(
        compiled_lines(&compiled).any(asks_for_the_systems_reach),
        "a `mod tests` that is no test's"
    );
}

/// A transaction's wall is moved to another organization in one place: where an
/// account's own space is stored with the account, under an identifier made there.
/// Anywhere else, moving it would put rows into an organization the request did not
/// name, or read them from it. The setting is found by its constant and by its name
/// (`fvoci.org`) alike, and a setting the store makes is one of the few it knows.
#[test]
fn the_wall_of_a_transaction_is_moved_in_one_place() {
    // What a statement of the store may set: its time limit, the organization of the
    // transaction (by the constant), and the system's reach (by the constant, or by
    // name where `the_systems_reach_is_asked_for_in_few_places` holds it). A setting
    // named another way, by a parameter or a built string, would hide either.
    const SETTINGS: [&str; 5] = [
        "'statement_timeout'",
        "'\", crate::ORG_SETTING,",
        "'{ORG_SETTING}'",
        "'{SYSTEM_SETTING}'",
        "'fvoci.system'",
    ];
    let store = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&store, &mut files);
    let mut callers = Vec::new();
    let mut setting = Vec::new();
    let mut unknown = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        let name = file
            .strip_prefix(&store)
            .expect("under the sources")
            .to_string_lossy()
            .replace('\\', "/");
        for line in compiled_lines(&text) {
            let code = line.trim_start();
            if !code.starts_with("pub(crate) async fn in_new_organization") {
                for _ in code.matches("in_new_organization(") {
                    callers.push(name.clone());
                }
            }
            // The setting by its constant or by its name in a literal, which would move
            // the wall as well; reading it (`current_setting`) moves nothing.
            let reads_alone = code.contains("current_setting(") && !code.contains("set_config(");
            if !code.starts_with("pub(crate) const ORG_SETTING") && !reads_alone {
                for _ in code.matches("ORG_SETTING") {
                    setting.push(name.clone());
                }
                for _ in code.matches("fvoci.org") {
                    setting.push(name.clone());
                }
            }
            if let Some((_, set)) = code.split_once("set_config(")
                && !SETTINGS.iter().any(|known| set.starts_with(known))
            {
                unknown.push(format!("{name}: {code}"));
            }
        }
    }
    callers.sort();
    setting.sort();
    // One caller (`accounts.rs`) and two uses of the setting: where a transaction begins
    // (`lib.rs`) and where `in_new_organization` moves it (`db.rs`).
    assert_eq!(
        callers,
        ["accounts.rs"],
        "call sites of in_new_organization"
    );
    assert_eq!(
        setting,
        ["db.rs", "lib.rs"],
        "uses of the organization's setting"
    );
    assert_eq!(
        unknown,
        Vec::<String>::new(),
        "settings made but those known"
    );
}

/// The files of the server that say whose rows a handle reaches: the way into a
/// workspace, the templates (as the system organization), the start (the one
/// organization of the routes that name no workspace), the housekeeping, the
/// application's own `scoped`, the erasing of an account (each organization the store
/// says it has something in), the asking to delete one and the first password of one (the account's own space), and the documents of bodies edited together, which the
/// server writes to their cards as the organization of each when it starts and stops;
/// and the notifications, which ask as the organization a stored row is of whether its
/// person reads what it is about (the row is the server's own, read by its person or
/// off the list of whom to tell). All of them are the logic's; no handler names one. A handler that named an organization by what a request
/// says, past the extractor, would open the wall from the inside.
#[test]
fn the_server_names_an_organization_for_a_handle_in_few_places() {
    const NAMING: &str = ".scoped( for_org( Tenant::org( Tenant::Org( .in_organization(";
    const ALLOWED: [&str; 8] = [
        // The space of the account that asks what goes with it: named by its owner.
        "app/account_deletion.rs",
        "app/account_erasure.rs",
        "app/housekeeping.rs",
        "app/mod.rs",
        "app/notifications.rs",
        "app/templates.rs",
        // And the space of the account that set its first password, named by its
        // owner: what the session followed of it ends there (`App::shut_own_space_to`).
        "app/workspaces.rs",
        "collab/mod.rs",
    ];
    let server = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory")
        .join("server/src");
    let mut files = Vec::new();
    rust_sources(&server, &mut files);
    let mut naming = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        let names = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .any(|line| NAMING.split(' ').any(|naming| line.contains(naming)));
        if names {
            naming.push(
                file.strip_prefix(&server)
                    .expect("under the server's sources")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    naming.sort();
    assert_eq!(
        naming, ALLOWED,
        "the files that name an organization for a handle"
    );
}

/// The files of the server that take the housekeeping's reach (`App::housekeeping`),
/// which is the system's, behind a name `the_systems_reach_is_asked_for_in_few_places`
/// does not look for: the jobs the server runs by itself (the start and the schedule
/// in `lib.rs`, the housekeeping, the upkeep of the search index, the list of whom to
/// tell and the notifications read long ago, the meetings that come up), the erasing
/// of an account, which is of several organizations, and the operator's command on the
/// administration socket. Nothing that answers the request of a session or a token is
/// among them: a handler that took it would read every organization for whoever asked.
#[test]
fn the_housekeepings_reach_is_taken_in_few_places() {
    const ALLOWED: [&str; 7] = [
        "api/admin.rs",
        "app/account_erasure.rs",
        "app/course_events.rs",
        "app/housekeeping.rs",
        "app/notifications.rs",
        "lib.rs",
        "search/upkeep.rs",
    ];
    let server = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory")
        .join("server/src");
    let mut files = Vec::new();
    rust_sources(&server, &mut files);
    assert!(files.len() > 50, "the sources are found: {}", files.len());
    let mut taking = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        if compiled_lines(&text).any(takes_the_housekeepings_reach) {
            taking.push(
                file.strip_prefix(&server)
                    .expect("under the server's sources")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    taking.sort();
    assert_eq!(
        taking, ALLOWED,
        "the files that take the housekeeping's reach"
    );
}

/// Whether a line of code takes the housekeeping's reach: by the method, however it is
/// called.
fn takes_the_housekeepings_reach(line: &str) -> bool {
    line.contains(".housekeeping()") || line.contains("::housekeeping(")
}

/// Either way of taking the housekeeping's reach is found on its own; the module of
/// that name, and a word of a message, take nothing.
#[test]
fn every_way_of_taking_the_housekeepings_reach_is_found() {
    for line in [
        "        let app = self.housekeeping();",
        "    let everyone = App::housekeeping(&app);",
    ] {
        assert!(takes_the_housekeepings_reach(line), "{line}");
    }
    for line in [
        "mod housekeeping;",
        "pub use housekeeping::TrashPurged;",
        "    \"the housekeeping stops and the server goes down\"",
    ] {
        assert!(!takes_the_housekeepings_reach(line), "{line}");
    }
}

/// The tests that connect to PostgreSQL as a superuser, whom no policy holds: those of
/// what the server and the store make of such a role, and nothing else. A test that
/// took that connection for convenience would show nothing of the wall.
#[test]
fn few_tests_connect_as_a_superuser() {
    // The last is this file, which names what it looks for.
    const ALLOWED: [&str; 7] = [
        "server/tests/api/common.rs",
        "server/tests/api/organizations.rs",
        "server/tests/api/table_owner.rs",
        "store/src/testing.rs",
        "store/tests/store/table_owner.rs",
        "store/tests/store/tenancy_sources.rs",
        "store/tests/store/tenancy_tables.rs",
    ];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory");
    let mut files = Vec::new();
    rust_sources(crates, &mut files);
    let mut connecting: Vec<String> = files
        .iter()
        .filter(|file| {
            let text = std::fs::read_to_string(file).expect("a source file");
            [
                "create_as_superuser",
                "create_as_role_with_bypassrls",
                "create_owned_apart",
                "connecting_as_superuser",
                "SUPERUSER_CONN_STRING_ENV",
            ]
            .iter()
            .any(|name| text.contains(name))
        })
        .map(|file| {
            file.strip_prefix(crates)
                .expect("under the crates directory")
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    connecting.sort();
    assert_eq!(connecting, ALLOWED, "the files that connect as a superuser");
}

/// What leaves the server for an address its operator chose, the webhooks of
/// `block_change_webhooks`, is posted from one place in the server
/// (`App::tell_webhooks`), which posts nothing of an account's own space. A second
/// place that posted would post what the first holds back.
#[test]
fn the_operators_webhooks_are_posted_from_one_place() {
    let server = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the crates directory")
        .join("server/src");
    let mut files = Vec::new();
    rust_sources(&server, &mut files);
    let mut posting = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("a source file");
        let name = file
            .strip_prefix(&server)
            .expect("under the server's sources")
            .to_string_lossy()
            .replace('\\', "/");
        for line in text.lines() {
            let code = line.trim_start();
            if code.starts_with("//") || code.starts_with("pub async fn notify_update(") {
                continue;
            }
            if code.contains("notify_update(") || code.contains("inner.webhook") {
                posting.push(name.clone());
            }
        }
    }
    posting.dedup();
    assert_eq!(
        posting,
        ["app/webhooks.rs"],
        "the lines that reach the webhook client"
    );
}

/// Every `store/src` module that reaches across the organization wall (`system()`) and
/// reads from an organization-scoped table (`ORG_TABLES`) must explicitly bind a scoping
/// predicate (`org_id`, `workspace_id`, `container_id`, `recipient_id`, `user_id`,
/// `owner_id`, `actor_id`, `subject_id`, `created_by`, `written_by`, or `token`) so
/// SQLite personal spaces and shared organizations cannot mix (`1.4.3 H-5`).
#[test]
fn system_queries_on_org_tables_scope_by_caller_or_open_organization() {
    const SYSTEM_READERS: [&str; 10] = [
        "notifications.rs",
        "notification_triage.rs",
        "time_entries.rs",
        "account_deletion.rs",
        "account_erasure.rs",
        "directory.rs",
        "directory/every_organization.rs",
        "directory/sign_in.rs",
        "operator_records.rs",
        "visibility.rs",
    ];
    const SCOPING_KEYS: [&str; 12] = [
        "org_id",
        "workspace_id",
        "container_id",
        "recipient_id",
        "user_id",
        "owner_id",
        "actor_id",
        "subject_id",
        "created_by",
        "written_by",
        "token",
        "id = ",
    ];
    let store_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for rel in SYSTEM_READERS {
        let text = std::fs::read_to_string(store_src.join(rel)).expect("system reader source");
        let prod: String = compiled_lines(&text).collect::<Vec<_>>().join("\n");
        let mentions_org_table = fvoci_store::testing::ORG_TABLES.iter().any(|table| {
            prod.contains(&format!("FROM {table} "))
                || prod.contains(&format!("FROM {table}\n"))
                || prod.contains(&format!("JOIN {table} "))
        });
        if mentions_org_table {
            assert!(
                SCOPING_KEYS.iter().any(|key| prod.contains(key)),
                "{rel} queries ORG_TABLES under system() without an explicit scoping predicate"
            );
        }
    }
}

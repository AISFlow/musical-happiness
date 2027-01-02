//! A server whose file storage takes nothing when it starts: it starts all the same,
//! owes the built-in templates, and stores them once the storage takes their files. And a
//! server on the database of an older one: it stores the templates that came since.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fvoci_model::{Container, OrgRole, User, UserWorkspace, WorkspaceRole, new_id};
use fvoci_server::config::Configuration;

use crate::common::{PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer, USER1_USERNAME};
use crate::templates::with_templates;

/// How many built-in templates a reader is listed: each once, in one language.
const TEMPLATES: usize = 10;

/// The title of the built-in welcome board, in English.
const WELCOME_TITLE: &str = "Getting started with FVOCI";

/// A directory of the test `name` that exists and takes no file.
fn dead_storage(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("api-tests")
        .join(format!("dead-storage-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("the directory is made");
    set_mode(&directory, READ_ONLY);
    directory
}

/// The directory's mode when it takes files, and when it takes none.
const WRITABLE: u32 = 0o755;
const READ_ONLY: u32 = 0o555;

fn set_mode(directory: &Path, mode: u32) {
    std::fs::set_permissions(directory, std::fs::Permissions::from_mode(mode))
        .expect("the permissions of the test's directory are set");
}

/// The built-in templates the first user is listed.
async fn listed(ts: &TestServer) -> usize {
    ts.client
        .get(&format!("{ROOT_WS}/templates"))
        .await
        .ok_json::<Vec<Container>>()
        .iter()
        .filter(|board| board.is_builtin)
        .count()
}

/// Starts a server that stores the templates as it starts, on the file storage
/// `configure` names, which takes no file.
async fn started_on_dead_storage(configure: fn(&mut Configuration)) -> TestServer {
    let mut ts = Setup::native()
        .with_templates()
        .configure(configure)
        .try_start()
        .await
        .expect("run as an unprivileged user: the server starts though the write fails");
    // Seed user1 directly in the store without going through `/register` (which asks for a
    // welcome board and so tries to store the templates), so these tests control the exact
    // moment owed templates are first requested.
    let mut user = User {
        id: new_id(),
        username: USER1_USERNAME.to_owned(),
        email: "user1@sample.com".to_owned(),
        password_hash: fvoci_server::auth::password::hash_password(PASSWORD).expect("a hash"),
        ..User::default()
    };
    ts.app
        .store()
        .create_user(&mut user)
        .await
        .expect("user1 is stored");
    if ts
        .app
        .store()
        .is_organization_member(&user.id)
        .await
        .expect("checked membership")
    {
        ts.app
            .store()
            .execute_unchecked(&format!(
                "UPDATE organization_members SET role = '{}' WHERE CAST(user_id AS TEXT) = '{}'",
                OrgRole::Admin.as_str(),
                user.id
            ))
            .await
            .expect("user1 promoted to organization admin");
    } else {
        ts.app
            .store()
            .add_organization_member(&user.id, OrgRole::Admin)
            .await
            .expect("user1 administers the organization");
    }
    if ts
        .app
        .store()
        .add_workspace_member(ROOT_WORKSPACE_ID, &user.id, WorkspaceRole::Admin)
        .await
        .is_err()
    {
        ts.app
            .store()
            .execute_unchecked(&format!(
                "UPDATE workspace_members SET role = '{}' \
                 WHERE CAST(workspace_id AS TEXT) = '{ROOT_WORKSPACE_ID}' \
                 AND CAST(user_id AS TEXT) = '{}'",
                WorkspaceRole::Admin.as_str(),
                user.id
            ))
            .await
            .expect("user1 promoted to root workspace admin");
    }
    ts.client = ts.login(USER1_USERNAME, PASSWORD).await;
    assert!(
        ts.app.owes_templates(),
        "the templates are owed (run as an unprivileged user: root writes where nobody may)"
    );
    ts
}

/// The storage is dead through the start and comes back: until then the list has no
/// built-in template and every attempt leaves them owed; then the next attempt stores
/// them. That the templates are owed does not make the server unready.
#[tokio::test]
async fn a_server_starts_without_its_file_storage_and_stores_the_templates_when_it_is_back() {
    fn configure(config: &mut Configuration) {
        config.file_storage_path = dead_storage("attempts").display().to_string();
    }
    let ts = started_on_dead_storage(configure).await;
    let storage = PathBuf::from(&ts.app.config().file_storage_path);

    assert_eq!(
        listed(&ts).await,
        0,
        "no template is listed without its files"
    );
    assert!(
        !ts.app.restock_templates().await,
        "the storage takes nothing yet"
    );
    assert!(ts.app.owes_templates(), "still owed");
    assert_eq!(listed(&ts).await, 0);

    set_mode(&storage, WRITABLE);
    ts.anonymous().get("/ready").await.check_ok();
    assert!(
        ts.app.owes_templates(),
        "ready, and the templates still owed"
    );

    assert!(
        ts.app.restock_templates().await,
        "the storage takes the files"
    );
    assert!(!ts.app.owes_templates(), "nothing is owed");
    assert_eq!(listed(&ts).await, TEMPLATES);
    assert!(
        ts.app.restock_templates().await,
        "and nothing is done again"
    );
    ts.teardown().await;
}

/// Somebody who would have been listed the templates makes the server try: the request
/// is answered with what there is, and the templates are there soon after.
#[tokio::test]
async fn a_list_of_templates_that_are_owed_has_them_stored_in_the_background() {
    fn configure(config: &mut Configuration) {
        config.file_storage_path = dead_storage("listed").display().to_string();
    }
    let ts = started_on_dead_storage(configure).await;
    set_mode(Path::new(&ts.app.config().file_storage_path), WRITABLE);

    // Listed while they are stored, to see none or all; within a minute, as the attempt
    // that takes a second alone takes more than ten under the load of a whole run.
    let deadline = tokio::time::Instant::now() + Duration::from_mins(1);
    let mut templates = listed(&ts).await;
    while templates != TEMPLATES && tokio::time::Instant::now() < deadline {
        assert_eq!(templates, 0, "none of them or all of them");
        tokio::time::sleep(Duration::from_millis(100)).await;
        templates = listed(&ts).await;
    }
    assert_eq!(templates, TEMPLATES, "stored within a minute of the list");
    assert!(!ts.app.owes_templates(), "nothing is owed");
    ts.teardown().await;
}

/// A new account's first board is asked for while the templates are owed: the request
/// stores them itself, since it has nothing to copy otherwise.
#[tokio::test]
async fn a_first_board_asked_for_while_the_templates_are_owed_stores_them() {
    fn configure(config: &mut Configuration) {
        config.file_storage_path = dead_storage("onboard").display().to_string();
    }
    let ts = started_on_dead_storage(configure).await;
    ts.client
        .post_empty(&format!("{ROOT_WS}/onboard"))
        .await
        .check_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR);
    assert!(ts.app.owes_templates(), "still owed");

    set_mode(Path::new(&ts.app.config().file_storage_path), WRITABLE);
    ts.client
        .post_empty(&format!("{ROOT_WS}/onboard"))
        .await
        .check_ok();
    assert!(!ts.app.owes_templates(), "nothing is owed");
    assert_eq!(listed(&ts).await, TEMPLATES);
    ts.teardown().await;
}

/// The titles of the containers whose `column` is `id`, in whichever organization, once the
/// work the requests started is done: waited for as work, not by the clock, as an attempt
/// to store the templates takes a second alone, and more than ten under the load of a whole
/// run on one database.
async fn titles_once_settled(ts: &TestServer, column: &str, id: &str) -> Vec<String> {
    assert!(
        ts.app.finish_background(Duration::from_mins(1)).await,
        "the work the request started ends"
    );
    let query =
        format!("SELECT title FROM containers WHERE CAST({column} AS TEXT) = '{id}' ORDER BY id");
    let titles = ts.app.store().system().texts_unchecked(&query).await;
    titles.expect("the boards are read")
}

/// Somebody a link lets in while the templates are owed is let in all the same: with no
/// board, whole or half made, while the storage takes nothing, and with their welcome board
/// once it does, as the work that makes it stores the templates in the background first.
#[tokio::test]
async fn a_member_let_in_while_the_templates_are_owed_has_them_stored_in_the_background() {
    fn configure(config: &mut Configuration) {
        config.file_storage_path = dead_storage("joined").display().to_string();
    }
    let ts = started_on_dead_storage(configure).await;
    for (name, mode, board) in [
        ("early", READ_ONLY, None),
        ("late", WRITABLE, Some(WELCOME_TITLE)),
    ] {
        set_mode(Path::new(&ts.app.config().file_storage_path), mode);
        let request = serde_json::json!({
            "token": ts.member_link().await,
            "account": {"username": name, "email": format!("{name}@sample.com"), "password": PASSWORD},
        });
        ts.anonymous()
            .post("/invitations/accept", &request)
            .await
            .check_ok();
        let member = ts.login(name, PASSWORD).await.me().await.id;
        let made = titles_once_settled(&ts, "created_by", &member).await;
        assert_eq!(made, Vec::from_iter(board), "{name}");
        assert_eq!(ts.app.owes_templates(), board.is_none(), "{name}");
    }
    ts.teardown().await;
}

/// An organization founded while the templates are owed is founded all the same, its first
/// workspace with the welcome board or with none, as a new member is.
#[tokio::test]
async fn a_workspace_founded_while_the_templates_are_owed_has_its_board_once_they_are_stored() {
    fn configure(config: &mut Configuration) {
        config.file_storage_path = dead_storage("founded").display().to_string();
        "open".clone_into(&mut config.org_creation);
    }
    let ts = started_on_dead_storage(configure).await;
    for (name, mode, board) in [
        ("Early", READ_ONLY, None),
        ("Late", WRITABLE, Some(WELCOME_TITLE)),
    ] {
        set_mode(Path::new(&ts.app.config().file_storage_path), mode);
        let request = serde_json::json!({"name": name});
        let founded: UserWorkspace = ts.client.post("/org", &request).await.created_json();
        let made = titles_once_settled(&ts, "workspace_id", &founded.id).await;
        assert_eq!(made, Vec::from_iter(board), "{name}");
        assert_eq!(ts.app.owes_templates(), board.is_none(), "{name}");
    }
    ts.teardown().await;
}

/// A database that an older server stored its built-in templates in, of the version before
/// and without the lecture planner, gets the planner in either language as the server is
/// started again; the board somebody made of an old template stays as it is.
#[tokio::test]
async fn a_database_of_the_version_before_gets_the_lecture_planner_and_keeps_what_was_copied() {
    let ts = with_templates().await;
    // The built-in templates are the system's: to any other organization they are read-only.
    let store = ts.system_store();
    let made = ts
        .client
        .post_empty(&format!("{ROOT_WS}/onboard"))
        .await
        .ok_json::<serde_json::Value>();
    let id = made["boardId"].as_str().expect("an id");
    let copied = format!("{ROOT_WS}/containers/{id}");
    let read = async |path: &str| {
        let answer = ts.client.get(path).await;
        answer.ok_json::<serde_json::Value>()
    };
    let cards = format!("{ROOT_WS}/boards/{id}/cards");
    let before = (read(&copied).await, read(&cards).await);
    assert_ne!(before.1, serde_json::json!([]), "the board has cards");

    let planner = "is_builtin AND properties->>'templateKey' = 'csat-lecture-planner'";
    for older in [
        format!(
            "DELETE FROM blocks WHERE container_id IN (SELECT id FROM containers WHERE {planner})"
        ),
        format!("DELETE FROM containers WHERE {planner}"),
        "UPDATE containers SET template_version = 0 WHERE is_builtin".to_owned(),
    ] {
        let changed = store.execute_unchecked(&older).await.expect("made older");
        assert_ne!(changed, 0, "{older}");
    }
    assert_eq!(
        listed(&ts).await,
        TEMPLATES - 1,
        "as the older server left it"
    );

    assert!(
        ts.app.init_templates().await.expect("stored"),
        "they were old"
    );
    let languages = store
        .texts_unchecked(&format!(
            "SELECT properties->>'templateLanguage' FROM containers WHERE {planner} ORDER BY 1"
        ))
        .await;
    assert_eq!(languages.expect("the planners are read"), ["en", "ko"]);
    assert_eq!(listed(&ts).await, TEMPLATES);
    assert_eq!(
        (read(&copied).await, read(&cards).await),
        before,
        "what was copied"
    );
    assert!(!ts.app.init_templates().await.expect("read"), "now current");
    ts.teardown().await;
}

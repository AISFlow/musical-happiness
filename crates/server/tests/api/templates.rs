//! The built-in template boards: listed in a language, stored once, and copied with
//! their files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use fvoci_model::{
    Block, Container, ContainerKind, ContainerPatch, ContainerVisibility, FileRecord,
};
use fvoci_store::{BlockFilter, LooseState, Tenant};
use serde_json::{Value, json};

use crate::common::{
    Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};
use crate::steps::Steps;

/// How many built-in templates there are, and in how many languages each is written.
const TEMPLATES: usize = 10;
const LANGUAGES: usize = 2;

/// A server with the built-in templates and the users of the tests.
pub(crate) async fn with_templates() -> TestServer {
    let setup = Setup::native().with_templates();
    setup.start().await.init_basic().await
}

/// The templates of a workspace, as `client` lists them.
async fn templates_of(client: &Client, ws: &str) -> Vec<Container> {
    client.get(&format!("{ws}/templates")).await.ok_json()
}

/// Whether the template is the marked one, a new account's first board.
fn is_welcome(board: &Container) -> bool {
    board.properties.0.get("onboarding") == Some(&json!(true))
}

/// The templates that are stored, each language counted.
async fn stored(ts: &TestServer) -> Vec<Container> {
    let stored = ts.app.store().get_builtin_templates().await;
    stored.expect("the built-in templates")
}

/// The welcome template of the system loses its mark, as in a database whose templates are of
/// an older version.
async fn unmark(ts: &TestServer, welcome: &str) {
    let unmark = ContainerPatch {
        deleted_properties: vec!["onboarding".to_owned()],
        ..ContainerPatch::default()
    };
    let store = ts.system_store();
    let unmarked = store.patch_container(welcome, &unmark, "").await;
    unmarked.expect("the mark is removed");
}

/// A record of the file `name` of a template.
fn a_file_of(template: &Container, name: &str) -> FileRecord {
    FileRecord {
        id: fvoci_model::new_id(),
        container_id: template.id.clone(),
        stored_name: name.to_owned(),
        name: name.to_owned(),
        size: 3,
        path: format!("{}/{name}", template.id),
        created_at: 1,
        ..FileRecord::default()
    }
}

/// The built-in templates are listed, each with blocks, and each can be duplicated into
/// a non-template board.
#[tokio::test]
async fn get_templates_returns_the_built_in_templates() {
    let ts = with_templates().await;
    let boards = templates_of(&ts.client, ROOT_WS).await;
    assert_eq!(
        boards.len(),
        TEMPLATES,
        "every template once, in one language"
    );
    for board in &boards {
        let is = (board.is_template, board.visibility, board.template_version);
        let open = (true, ContainerVisibility::Open, 1);
        assert_eq!(is, open, "{}: a template, open, current", board.title);
    }
    let mut titles = boards.iter().map(|board| board.title.as_str());
    assert!(
        titles.any(|title| title == "Getting started with FVOCI"),
        "the welcome board is present"
    );

    let first = &boards[0].id;
    let blocks = crate::blocks::blocks_of_in(&ts.client, ROOT_WORKSPACE_ID, first).await;
    assert!(!blocks.is_empty(), "the template has blocks");
    let mut steps = Steps::of(&ts);
    steps.name("first", first.as_str());
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    let asked = r"
# The copy is not a template, and has blocks.
POST {root}/containers/{first}/duplicate?toWorkspace={root-workspace} {} => 201
  | /containers/0/isTemplate is false | /blocks/0 not null";
    steps.run(asked).await;
    ts.teardown().await;
}

/// The titles of the built-in templates listed for the client's user when the request
/// accepts `language` (says nothing when empty).
async fn titles_listed(client: &Client, language: &str) -> Vec<String> {
    let mut boards = templates_accepting(client, language).await;
    boards.retain(|board| board.is_builtin);
    boards.into_iter().map(|board| board.title).collect()
}

/// `getTemplates` of the root workspace by `client`, with an `Accept-Language` unless
/// `language` is empty.
async fn templates_accepting(client: &Client, language: &str) -> Vec<Container> {
    let mut request = client.request(reqwest::Method::GET, &format!("{ROOT_WS}/templates"));
    if !language.is_empty() {
        request = request.header(reqwest::header::ACCEPT_LANGUAGE, language);
    }
    Client::send(request).await.ok_json()
}

/// The built-in templates are listed in one language: that of the user's settings;
/// where the settings leave it to the device, or name a language no template is written
/// in, the one the request accepts first; failing both, English. Each language has
/// every template.
#[tokio::test]
async fn the_templates_are_listed_in_the_language_of_the_settings_or_else_of_the_request() {
    let ts = with_templates().await;
    let client = &ts.client;
    let english = titles_listed(client, "").await;
    let korean = titles_listed(client, "ko-KR").await;
    assert_eq!(english.len(), TEMPLATES, "{english:?}");
    assert_eq!(korean.len(), TEMPLATES, "{korean:?}");
    assert_eq!(english[0], "Getting started with FVOCI", "the first");
    assert_eq!(korean[0], "FVOCI 시작하기", "the first in Korean");
    assert!(
        english.iter().all(|title| !korean.contains(title)),
        "no template is in both lists: {english:?} {korean:?}"
    );
    // Of several, the heaviest of the server's languages.
    let several = "ja, en;q=0.5, ko;q=0.8";
    for (language, titles) in [("en", &english), ("ja", &english), (several, &korean)] {
        assert_eq!(&titles_listed(client, language).await, titles, "{language}");
    }

    let settings = json!({"language": "ko"});
    let set = client.patch("/users/me/settings", &settings).await;
    set.check_ok();
    for accepted in ["", "en"] {
        let listed = titles_listed(client, accepted).await;
        assert_eq!(listed, korean, "set to ko, where {accepted:?} is accepted");
    }
    // The other user's settings are their own.
    let anothers = titles_listed(&ts.client2, "").await;
    assert_eq!(anothers, english, "another user");
    ts.teardown().await;
}

/// `GET /w/0/templates` without a session is a 401.
#[tokio::test]
async fn get_templates_without_a_session_is_401() {
    let ts = with_templates().await;
    let listed = ts.anonymous().get(&format!("{ROOT_WS}/templates")).await;
    listed.check_unauthorized();
    ts.teardown().await;
}

/// A server on a database that already has current templates does not import them
/// again, and starts without them when not asked for. Also measures the startup cost of
/// template initialization.
#[tokio::test]
async fn template_initialization_is_idempotent_and_measured() {
    // A server without templates starts quickly.
    let without = Instant::now();
    let plain = Setup::native().start().await;
    let plain_cost = without.elapsed();
    assert_eq!(stored(&plain).await.len(), 0, "none without initialization");
    plain.teardown().await;

    // A server with templates imports them, every one in every language.
    let with = Instant::now();
    let ts = Setup::native().with_templates().start().await;
    let with_cost = with.elapsed();
    assert_eq!(stored(&ts).await.len(), TEMPLATES * LANGUAGES);

    // Re-running initialization on the same, already-current database is a no-op.
    let done = ts.app.init_templates().await.expect("init is idempotent");
    assert!(!done, "no re-import was needed");
    assert_eq!(stored(&ts).await.len(), TEMPLATES * LANGUAGES, "unchanged");
    println!(
        "TEMPLATE_INIT_COST without={plain_cost:?} with={with_cost:?} delta={:?}",
        with_cost.saturating_sub(plain_cost)
    );
    ts.teardown().await;
}

/// Built-in templates among which a language has no marked welcome board are imported
/// again at the next start, so that a new account finds its first board. Once each
/// language has a marked one, nothing is imported.
#[tokio::test]
async fn templates_without_the_onboarding_mark_are_imported_again() {
    let ts = with_templates().await;
    let marked = |boards: &[Container]| {
        let marked = boards.iter().filter(|board| is_welcome(board));
        marked.map(|board| board.id.clone()).collect::<Vec<_>>()
    };
    let before = templates_of(&ts.client, ROOT_WS).await;
    let marked_before = marked(&before);
    assert_eq!(marked_before.len(), 1, "one marked template at first");
    let again = ts.app.init_templates().await.expect("the check runs");
    assert!(!again, "current templates are not imported again");

    unmark(&ts, &marked_before[0]).await;
    let again = ts.app.init_templates().await.expect("the import runs");
    assert!(again, "templates without a marked one are imported again");
    let after = templates_of(&ts.client, ROOT_WS).await;
    assert_eq!(after.len(), before.len(), "the same number of templates");
    let marked_after = marked(&after);
    assert_eq!(marked_after.len(), 1, "one marked template again");
    assert_ne!(marked_after, marked_before, "a newly imported board");
    let onboarded = ts.client.post_empty(&format!("{ROOT_WS}/onboard")).await;
    onboarded.check_ok();
    ts.teardown().await;
}

/// The built-in templates are open boards that every user is offered. Could one be
/// joined, anyone would become its editor and change what every new user's first board
/// is copied from. A template is not joined, and so nobody becomes a member of a
/// built-in one.
#[tokio::test]
async fn a_built_in_template_cannot_be_joined_or_changed() {
    let ts = with_templates().await;
    let mut steps = Steps::of(&ts);
    let templates = templates_of(&ts.client, ROOT_WS).await;
    let welcome = templates.iter().find(|board| is_welcome(board));
    let welcome = welcome.expect("the welcome template is built in");
    steps.name("welcome", welcome.id.as_str());
    let join = format!("{ROOT_WS}/containers/{}/join", welcome.id);
    ts.client.post_empty(&join).await.check_error(
        reqwest::StatusCode::FORBIDDEN,
        "a template cannot be joined",
    );
    let asked = r#"
# Without a membership there is no way to write to it.
PATCH {root}/containers/{welcome} {"title": "taken over"} => 403
DELETE {root}/containers/{welcome} => 403
GET {root}/boards/{welcome}/cards => 200 | card=/0/id
PATCH {root}/cards/{card} {"title": "taken over"} => 403
POST {root}/containers/{welcome}/members => 403
# Reading and copying it is what it is for.
POST {root}/containers/{welcome}/duplicate => 201"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The folder of the built-in template files.
fn template_folder() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/templates")
}

/// The built-in template files (`assets/templates/`), in the order of their names.
pub(crate) fn template_files() -> Vec<Value> {
    let entries = std::fs::read_dir(template_folder()).expect("the folder of the templates");
    let paths = entries.map(|entry| entry.expect("an entry").path());
    let mut paths: Vec<_> = paths
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect();
    paths.sort();
    let read = |path: &std::path::PathBuf| {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()))
    };
    paths.iter().map(read).collect()
}

/// The `member` of each template file, one after the other.
fn each_of<'f>(files: &'f [Value], member: &'f str) -> impl Iterator<Item = &'f Value> {
    files
        .iter()
        .flat_map(move |file| file[member].as_array().into_iter().flatten())
}

/// How many of the property values of a card's fields are dates (the only values that are
/// objects).
fn dates_of(card: &Value) -> usize {
    let values = card["fields"]["properties"].as_object();
    let values = values.into_iter().flat_map(serde_json::Map::values);
    values.filter(|value| value.is_object()).count()
}

/// How many cards or units of the template files have a body, and how many dates.
fn bodies_and_dates(files: &[Value]) -> (usize, usize) {
    let blocks = each_of(files, "cards").chain(each_of(files, "units"));
    let bodies = blocks.filter(|block| block["body"].is_object()).count();
    (bodies, each_of(files, "cards").map(dates_of).sum())
}

/// The built-in templates listed in English are the English files of `assets/templates/`,
/// every one of them: one marked as the welcome board, each with its key, the cards' bodies
/// as documents whose files are files of the board, dates in the shape of 5.7, and views
/// whose card order names cards of their board.
#[tokio::test]
async fn the_built_in_templates_are_the_template_files() {
    let ts = with_templates().await;
    for language in ["en", "ko"] {
        the_templates_listed_are_the_files_of(&ts, language).await;
    }
    ts.teardown().await;
}

/// What the blocks of templates held between them: bodies, dates, cards that have their
/// place on the board, and files that a body shows.
#[derive(Default)]
struct Seen {
    bodies: usize,
    dates: usize,
    ordered: usize,
    /// Each file once, however many bodies of its board show it.
    shown: BTreeSet<(String, String)>,
}

impl Seen {
    /// Counts the blocks of `board` in, reading each file a body shows and holding each
    /// card that is no template to a place on the board, and no view to an order of cards.
    async fn read(&mut self, client: &Client, board: &Container) {
        if board.kind == ContainerKind::Course {
            return self.read_course(client, &board.id).await;
        }
        for block in crate::blocks::blocks_of_in(client, ROOT_WORKSPACE_ID, &board.id).await {
            let title = &block.title;
            let written = serde_json::to_value(&block).expect("a block as JSON");
            if written["body"].is_object() {
                self.bodies += 1;
                for file in block.shown_files() {
                    read_whole(client, &board.id, &file).await;
                    self.shown.insert((board.id.clone(), file));
                }
            }
            self.dates += dates_of(&written);
            let fields = &written["fields"];
            if written["type"] == json!("card") {
                let order = fields["order"].as_str();
                if fields["isTemplate"] == json!(true) {
                    assert_eq!(order, None, "{title} is a template without a place");
                } else {
                    let placed = order.is_some_and(fvoci_model::is_order);
                    assert!(placed, "{title} has its place on the board");
                    self.ordered += 1;
                }
            }
            assert!(fields.get("cardOrder").is_none(), "{title} orders no cards");
        }
    }

    /// Counts the bodies of the units of a course, which has chapters and units.
    async fn read_course(&mut self, client: &Client, course: &str) {
        let units = format!("{ROOT_WS}/courses/{course}/units");
        let nodes: Vec<Value> = client.get(&units).await.ok_json();
        for kind in ["chapter", "unit"] {
            let has_one = nodes.iter().any(|node| node["kind"] == json!(kind));
            assert!(has_one, "a course template has a {kind}");
        }
        for node in nodes.iter().filter(|node| node["kind"] == json!("unit")) {
            let unit = format!("{units}/{}", node["id"].as_str().expect("unit id"));
            let unit: Value = client.get(&unit).await.ok_json();
            self.bodies += usize::from(unit["body"].is_object());
        }
    }
}

/// Reads a file of a template, as long as it is said to be.
async fn read_whole(client: &Client, board: &str, file: &str) {
    let place = format!("{ROOT_WS}/containers/{board}/files/{file}");
    let info: Value = client.get(&format!("{place}/info")).await.ok_json();
    let read = client.get(&place).await;
    read.check_ok();
    let size = info["size"].as_u64().and_then(|size| size.try_into().ok());
    assert_eq!(Some(read.body.len()), size, "{file} is read whole");
}

/// Holds the templates listed for a request that accepts `language` to the files
/// written in it.
async fn the_templates_listed_are_the_files_of(ts: &TestServer, language: &str) {
    let boards = templates_accepting(&ts.client, language).await;
    let mut files = template_files();
    files.retain(|template| template["language"] == json!(language));
    let keys = boards.iter();
    let mut keys: Vec<&str> = keys
        .filter_map(|board| board.properties.get_str("templateKey"))
        .collect();
    keys.sort_unstable();
    let expected = files.iter();
    let mut expected: Vec<&str> = expected
        .filter_map(|template| template["key"].as_str())
        .collect();
    expected.sort_unstable();
    assert_eq!(keys.len(), TEMPLATES, "{language}: {keys:?}");
    assert_eq!(keys, expected, "{language}: those of the files, each once");
    let welcome = boards.iter().filter(|board| is_welcome(board)).count();
    assert_eq!(welcome, 1, "{language}: one is marked as the welcome board");

    let mut seen = Seen::default();
    for board in &boards {
        seen.read(&ts.client, board).await;
    }
    let (bodies, dates) = bodies_and_dates(&files);
    assert!(bodies > 0 && dates > 0, "the files have bodies and dates");
    assert_eq!(
        seen.bodies, bodies,
        "{language}: the cards have their bodies"
    );
    assert_eq!(seen.dates, dates, "{language}: the dates, in the new shape");
    assert!(seen.ordered > 0, "{language}: the cards have their places");
    let named = each_of(&files, "files").count();
    assert!(named > 0, "{language}: the templates name files");
    let shown = seen.shown.len();
    assert_eq!(
        shown, named,
        "{language}: every one named is shown and read"
    );
}

/// The files of the stored templates are there, each at the place of its record: files
/// that bodies show, which a purge of the files that nothing shows leaves.
async fn the_files_of_the_templates_are_kept(ts: &TestServer) {
    let store = ts.system_store();
    let purged = store.collect_unreferenced_files(i64::MAX).await;
    let purged = purged.expect("the purge runs");
    assert!(purged.is_empty(), "no file of a template: {purged:?}");
    let mut new_files = 0;
    for board in stored(ts).await {
        let blocks = store.get_blocks(&BlockFilter::container(&board.id)).await;
        for block in blocks.expect("the blocks of a template") {
            for file in block.shown_files() {
                let record = store.get_file_record(&board.id, &file).await;
                let record = record.expect("a file a template shows is recorded");
                let kept = ts.app.files().exists(&record.path).await;
                let kept = kept.expect("the storage answers");
                assert!(kept, "{file} of {} is stored", board.title);
                new_files += 1;
            }
        }
    }
    assert!(new_files > 0, "the new templates show files");
}

/// An organization reads the records of the templates' files and changes none of them:
/// its purge of the files that nothing shows passes over a file of the system
/// organization's, also one that no body shows.
#[tokio::test]
async fn an_organizations_purge_leaves_the_files_of_the_templates() {
    let ts = with_templates().await;
    let templates = stored(&ts).await;
    // A file of a template that no body shows: what a purge takes, of its own.
    let unshown = a_file_of(&templates[0], "unshown.png");
    let saved = ts.system_store().save_file_record(&unshown).await;
    saved.expect("the file is recorded");
    let (template, name) = (&unshown.container_id, &unshown.stored_name);

    let ours = ts.app.store();
    assert!(
        matches!(ours.tenant(), Tenant::Org(_)),
        "the store of an organization"
    );
    let read = ours.get_file_record(template, name).await;
    read.expect("an organization reads the record");
    let purged = ours.collect_unreferenced_files(i64::MAX).await;
    let purged = purged.expect("the purge runs");
    assert!(purged.is_empty(), "nothing of the system's: {purged:?}");
    let kept = ts.system_store().get_file_record(template, name).await;
    kept.expect("the record is still there");
    ts.teardown().await;
}

/// Templates that are stored again take the files of the old ones with them, from the
/// storage too: the records go with the boards and their objects are doomed, which the
/// housekeeping removes.
#[tokio::test]
async fn templates_stored_again_remove_the_old_files() {
    let ts = with_templates().await;
    let templates = stored(&ts).await;
    let old = templates.iter().find(|board| is_welcome(board));
    let old = old.expect("the marked one");
    let file = a_file_of(old, "picture.png");
    let files = ts.app.files();
    let written = files.write(&file.path, &mut &b"png"[..]).await;
    written.expect("the file is stored");
    let saved = ts.system_store().save_file_record(&file).await;
    saved.expect("the file is recorded");
    unmark(&ts, &old.id).await;

    let again = ts.app.init_templates().await;
    assert!(again.expect("the templates are stored"), "stored again");
    // The old file is doomed with its record, and the housekeeping removes it.
    let housekeeping = ts.app.housekeeping();
    let now = fvoci_server::auth::now_millis();
    let removed = housekeeping.remove_doomed_objects(now).await;
    removed.expect("the doomed objects are removed");
    let left = files.exists(&file.path).await.expect("the storage answers");
    assert!(!left, "the old template's file is gone");
    the_files_of_the_templates_are_kept(&ts).await;
    ts.teardown().await;
}

/// Templates whose files cannot be written are not stored: no template is offered
/// without its file. What was being written is given up and left to the housekeeping,
/// and the next attempt stores them.
#[cfg(unix)]
#[tokio::test]
async fn templates_whose_files_cannot_be_written_are_not_stored() {
    use std::fs::{Permissions, create_dir_all, metadata, set_permissions};
    use std::os::unix::fs::PermissionsExt as _;

    let ts = Setup::native().start().await;
    let directory = Path::new(&ts.app.config().file_storage_path);
    create_dir_all(directory).expect("the test's directory exists");
    let permissions = metadata(directory).expect("its metadata").permissions();
    set_permissions(directory, Permissions::from_mode(0o555)).expect("no write permission");
    let attempt = ts.app.init_templates().await;
    set_permissions(directory, permissions).expect("restore before cleanup");

    assert!(
        attempt.is_err(),
        "run as an unprivileged user so the write fails"
    );
    assert_eq!(stored(&ts).await.len(), 0, "no template is stored");
    let left = ts.system_store().loose_objects().await;
    let left = left.expect("the listed objects");
    assert!(!left.is_empty(), "the place of the failed write is listed");
    assert!(
        left.iter().all(|object| object.state == LooseState::Doomed),
        "nothing is left as being written: {left:?}"
    );

    let again = ts.app.init_templates().await;
    assert!(
        again.expect("the templates are stored"),
        "with a storage that takes them, they are stored"
    );
    assert_eq!(stored(&ts).await.len(), TEMPLATES * LANGUAGES);
    ts.teardown().await;
}

/// A guest role follows the workspace, not the account shared by its memberships.
#[tokio::test]
async fn a_guest_uses_templates_in_the_workspace_where_they_are_a_member() {
    let ts = with_templates().await;
    let mut steps = Steps::of(&ts);
    steps.identify("member").await;
    steps.name("root-workspace", ROOT_WORKSPACE_ID);
    let asked = r#"
PUT {root}/members/{member} {"role": "guest"} => 200
member: GET {root}/templates => 404
# A member can still use templates elsewhere.
member: GET {ws}/templates => 200 | board=/0/id
member: GET {root}/containers/{board} => 404
member: GET {root}/boards/{board}/views => 404
member: GET {root}/boards/{board}/cards => 404
member: GET {root}/containers/{board}/members => 404
member: POST {root}/containers/{board}/duplicate {} => 404
member: GET {ws}/boards/{board}/views => 200
member: POST {ws}/containers/{board}/duplicate {} => 201
# An invited guest on a workspace-owned template still reads its blocks (200).
POST {root}/boards {"workspaceId": "{root-workspace}", "visibility": "private", "title": "Guest Invited Template",
  "isTemplate": true} => 201 | invited=/id
POST {root}/containers/{invited}/members {"userId": "{member}", "role": "viewer"} => 200
member: GET {root}/boards/{invited}/views => 200"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The cards of a board of the tests' workspace, by title, with their bodies.
async fn cards_by_title(client: &Client, board_id: &str) -> BTreeMap<String, Block> {
    let mut blocks = crate::blocks::blocks_of_in(client, TEST_WORKSPACE_ID, board_id).await;
    blocks.retain(|block| block.block_type == fvoci_model::BlockType::Card);
    let by_title = blocks.into_iter().map(|card| (card.title.clone(), card));
    by_title.collect()
}

/// A board made from a built-in template has files of its own, with the bytes of the
/// template's: the picture and the document of the welcome board are copied from the
/// system's organization into the user's. What its cards name, by a card relation and
/// in their bodies, are the cards of the copy.
#[tokio::test]
async fn a_board_made_from_a_template_has_its_own_files_and_names_its_own_cards() {
    let ts = with_templates().await;
    let templates = templates_of(&ts.client, TEST_WS).await;
    let welcome = templates.iter().find(|board| is_welcome(board));
    let welcome = welcome.expect("the welcome template is built in");
    let of_template = cards_by_title(&ts.client, &welcome.id).await;
    let made = ts.client.post_empty(&format!("{TEST_WS}/onboard")).await;
    let made: Value = made.ok_json();
    let board_id = made["boardId"].as_str().expect("a board id");
    let cards = cards_by_title(&ts.client, board_id).await;
    assert_eq!(
        cards.keys().collect::<Vec<_>>(),
        of_template.keys().collect::<Vec<_>>(),
        "the cards of the template"
    );
    let ids: Vec<&str> = cards.values().map(|card| card.id.as_str()).collect();

    // The files: the document of one card, the pictures of another.
    let document: &[&str] = &["viewer-sample.en.docx"];
    let pictures: &[&str] = &["board.png", "timeline.png"];
    for (title, assets) in [
        ("Attach files and open them right here", document),
        ("See the same cards five ways", pictures),
    ] {
        let files = cards[title].shown_files();
        assert_eq!(files.len(), assets.len(), "the files of {title}");
        let of_template = of_template[title].shown_files();
        assert!(
            files.iter().all(|file| !of_template.contains(file)),
            "{title} shows files of its own, not the template's"
        );
        for (file, asset) in files.iter().zip(assets) {
            let path = format!("{TEST_WS}/containers/{board_id}/files/{file}");
            let response = ts.client.get(&path).await;
            response.check_ok();
            let expected = std::fs::read(template_folder().join("files").join(asset));
            let expected = expected.expect("the asset is in the folder");
            assert_eq!(response.body, expected, "the bytes of {asset}");
        }
    }

    // A card relation names cards of the copy, and so does a body.
    let mut properties = welcome.card_properties.iter();
    let relation = properties
        .find(|property| property.property_type == fvoci_model::PropertyType::Relation)
        .expect("the welcome board has a card relation");
    let arranging = &cards["Filter, sort and group"];
    let links = &arranging.fields["properties"][relation.id.as_str()];
    let links = links.as_array().expect("a relation value");
    assert_eq!(links.len(), 2, "the two cards it comes after");
    for link in links {
        assert_eq!((&link["kind"], &link["lagDays"]), (&json!("fs"), &json!(0)));
        let named = link["card"].as_str().expect("a card");
        assert!(ids.contains(&named), "{named} is a card of the copy");
    }
    let writing = serde_json::to_value(&cards["Write in the body"].body).expect("a body");
    let mut referred = Vec::new();
    references(&writing, &mut referred);
    assert_eq!(
        referred,
        [cards["Open a card"].id.as_str()],
        "the body names the copy of the card it named"
    );
    ts.teardown().await;
}

/// The identifiers that the references of a body name, in the order they are written in.
fn references<'b>(node: &'b Value, named: &mut Vec<&'b str>) {
    if node["type"] == json!("reference") {
        named.extend(node["attrs"]["id"].as_str());
    }
    for child in node["content"].as_array().into_iter().flatten() {
        references(child, named);
    }
}

/// The cards of each template file are in the order of the file, as the server spreads
/// orders (`spread_view_orders`): the web's seeds are the same files, and its spread the
/// same function.
#[test]
fn the_cards_of_the_template_files_are_spread_in_their_order() {
    for template in template_files() {
        let ordinary: Vec<&Value> = template["cards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|card| card["fields"]["isTemplate"] != json!(true))
            .collect();
        let orders: Vec<&str> = ordinary
            .iter()
            .map(|card| card["fields"]["order"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(
            orders,
            fvoci_model::spread_view_orders(ordinary.len()),
            "{}",
            template["key"]
        );
    }
}

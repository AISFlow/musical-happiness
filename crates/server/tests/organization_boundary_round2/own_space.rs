//! The isolation of a user's own space: nobody but its owner reaches anything of it,
//! by any way the server has. Who asks is down the side of the table (an administrator
//! of the organization the owner works in, a member of it, a guest of it, an
//! administrator of another organization, somebody without a session, an account that
//! waits to be deleted) and the way is across (the routes of a workspace, the routes
//! that name a thing by its identifier under a workspace of the asker's own, the
//! routes of an organization, a search, an archive, the audit log, the websocket, a
//! public link, the operator's webhooks). The routes come from the contract and from
//! the inventory beside this file, so one that is added is asked too.

use std::time::Duration;

use axum::Router;
use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{
    Block, BlockPatch, BlockType, Category, Container, ContainerMember, ContainerRole,
    ContainerVisibility, DiaryEntryPatch, Mood, MoodChange, OrgKind, PublicLinkChange,
    UserWorkspace, Workspace, WorkspaceRole, new_id,
};
use fvoci_server::app::{App, ChangeNotification};
use fvoci_store::{Store, Tenant, testing::time_sql};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use super::answer;
use super::common::{
    ApiResponse, Client, PASSWORD, ROOT_WORKSPACE_ID, Setup, TestServer, UNKNOWN_ID,
    USER2_USERNAME, WebSocket, carried_out,
};
use super::fake_smtp::FakeSmtp;
use super::routes::{
    Asker, Items, a_comment_on, a_page_in, archive_entries, compare_resource_routes,
    compare_workspace_routes, fill_with_nothing, refusing_routes, workspace_routes,
};

/// A word that is in the title of everything the space holds, and nowhere else.
const SECRET: &str = "ownspacesecret";

/// The account of the space's owner, and the address it registers with.
const OWNER: &str = "space-owner";
const OWNERS_ADDRESS: &str = "space-owner@sample.com";

const SOON: Duration = Duration::from_secs(5);
const MOMENT: Duration = Duration::from_millis(300);
const OPEN: ContainerVisibility = ContainerVisibility::Open;
const PRIVATE: ContainerVisibility = ContainerVisibility::Private;
const QUIET: ChangeNotification = ChangeNotification::Suppress;

/// A user's own space with something of every kind in it, and its owner, who works in
/// the organization of the test server besides.
struct Space {
    owner: Client,
    owner_id: String,
    workspace: UserWorkspace,
    /// The server behind the wall of the space.
    app: App,
    board: Container,
    /// A private board the owner was not on and gave themselves a role on, as the
    /// workspace's administrator: the one record of the space's audit log.
    managed: Container,
    card: Block,
    page: Block,
    comment: Block,
    /// A diary of the space, which the owner made by its route, and the entry of a day
    /// of it, whose weather has the word.
    diary: Container,
    entry: Block,
    /// A course of the space, a chapter and a unit inside it, and a comment on the unit.
    course: Container,
    chapter: Block,
    unit: Block,
    unit_comment: Block,
    file: String,
    upload_id: String,
    category: String,
}

/// A thing of the space named with its word.
fn secret(what: &str) -> String {
    format!("{SECRET} {what}")
}

fn a_board(workspace_id: &str, visibility: ContainerVisibility, title: String) -> Container {
    Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility,
        title,
        ..Container::default()
    }
}

fn a_card(board_id: &str, title: String) -> Block {
    Block {
        id: new_id(),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        title,
        ..Block::default()
    }
}

async fn store_as_admin(store: &Store, board: &mut Container, user_id: &str) {
    let stored = store.insert_container_with_admin(board, user_id).await;
    stored.expect("a board and its admin");
}

/// What a route makes of `body`.
async fn made(client: &Client, path: &str, body: &Value) -> Value {
    let made = client.post(path, body).await;
    assert_eq!(made.status, StatusCode::CREATED, "{}", made.text());
    made.value()
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("its id").to_owned()
}

impl Space {
    async fn of_a_new_member(ts: &TestServer) -> Self {
        let owner = ts.add_user(OWNER).await;
        let owner_id = owner.me().await.id;
        let listed: Vec<UserWorkspace> = owner.get("/users/me/workspaces").await.ok_json();
        let own = listed.into_iter().find(|w| w.kind == OrgKind::Personal);
        let workspace = own.expect("their own space is listed");
        let tenant = Tenant::org(&workspace.org_id).expect("an identifier");
        let app = ts.app.scoped(tenant);
        let store = app.store();
        let mut board = a_board(&workspace.id, OPEN, secret("board"));
        store_as_admin(store, &mut board, &owner_id).await;
        let mut managed = a_board(&workspace.id, PRIVATE, secret("managed"));
        let stored = store.insert_container(&mut managed, &owner_id).await;
        stored.expect("a board of the space that its owner is not on");
        let role = json!({"userId": owner_id, "role": "admin"});
        let path = format!("/w/{}/containers/{}/members", workspace.id, managed.id);
        let given = owner.post(&path, &role).await;
        assert!(given.status.is_success(), "{}", given.text());
        let mut card = a_card(&board.id, secret("card"));
        let stored = store.insert_block(&mut card, &owner_id).await;
        stored.expect("its card");
        let mut data = SECRET.as_bytes();
        let file = app.save_file(&mut data, &board.id, "secret.txt").await;
        let request = crate::tus_file_request(&board.id, &format!("{SECRET}.txt"));
        let upload = app.create_tus_upload(&owner_id, request).await;
        let category = Category {
            name: secret("category"),
            user_id: owner_id.clone(),
            workspace_id: workspace.id.clone(),
            ..Category::default()
        };
        let category = app.create_category(category).await;
        let page = a_page_in(store, &workspace.id, &owner_id).await;
        let comment = a_comment_on(store, &page).await;
        let (diary, entry) = a_diary_of(&owner, store, &workspace.id).await;
        let (course, chapter, unit) = a_course_of(&owner, store, &workspace.id).await;
        let unit_comment = a_comment_on(store, &unit).await;
        Self {
            owner,
            owner_id,
            workspace,
            board,
            managed,
            card,
            page,
            comment,
            diary,
            entry,
            course,
            chapter,
            unit,
            unit_comment,
            file: file.expect("its file"),
            upload_id: upload.expect("an upload of the owner's").id,
            category: category.expect("a category of the space").id,
            app,
        }
    }

    /// What the routes that name a thing are asked about. A space has no people: no
    /// link into it and no group of them is there to name, and its owner, who works
    /// beside the askers, is theirs to see where they work together.
    fn items(&self) -> Items<'_> {
        Items {
            board: &self.board,
            automation: UNKNOWN_ID,
            card: &self.card,
            page: &self.page,
            comment: &self.comment,
            entry: Some(&self.entry),
            unit: &self.unit,
            unit_comment: &self.unit_comment,
            file: &self.file,
            upload_id: &self.upload_id,
            category: &self.category,
            user: UNKNOWN_ID,
            invitation: UNKNOWN_ID,
            team: UNKNOWN_ID,
            subscriber: (UNKNOWN_ID, UNKNOWN_ID),
        }
    }

    /// Whether `text` names anything of the space: its word, or an identifier.
    fn named_in(&self, text: &str) -> bool {
        let (space, page) = (&self.workspace, &self.page);
        let blocks = [&self.card, page, &self.comment, &self.entry];
        let units = [&self.chapter, &self.unit, &self.unit_comment];
        let boards = [&self.board, &self.managed, &self.diary, &self.course];
        let rest = [SECRET, &space.id, &space.org_id, &page.container_id];
        let stored = [&self.file, &self.upload_id, &self.category];
        let mut blocks = blocks.iter().chain(&units);
        blocks.any(|block| text.contains(&block.id))
            || boards.iter().any(|board| text.contains(&board.id))
            || rest.iter().any(|part| text.contains(part))
            || stored.iter().any(|part| text.contains(*part))
    }

    /// The path of what is under the space's workspace.
    fn at(&self, rest: &str) -> String {
        format!("/w/{}{rest}", self.workspace.id)
    }

    async fn changes_are_told(&self) {
        assert!(self.app.finish_background(SOON).await, "all is told");
    }

    async fn insert_card(&self, title: &str) -> Block {
        let mut card = a_card(&self.board.id, secret(title));
        insert(&self.app, &mut card, &self.owner_id).await;
        card
    }

    async fn patch(&self, id: &str, patch: &BlockPatch, telling: ChangeNotification) {
        let (app, by) = (&self.app, &self.owner_id);
        let changed = app.patch_block_unchecked(id, patch, by, telling).await;
        changed.expect("the owner's change");
    }

    /// Gives the entry a mood.
    async fn set_a_mood(&self) {
        let mood = DiaryEntryPatch {
            mood: MoodChange::Set(Mood::Good),
            ..DiaryEntryPatch::default()
        };
        let (mood, telling) = (mood.into_block_patch(), ChangeNotification::Send);
        self.patch(&self.entry.id, &mood, telling).await;
    }

    /// Shares a container of the space, and returns the link's token.
    async fn share(&self, container: &Container) -> String {
        let (app, on) = (&self.app, PublicLinkChange::On);
        let shared = app.set_public_link(&container.id, on, &self.owner_id).await;
        shared.expect("the owner shares it").token
    }
}

async fn insert(app: &App, card: &mut Block, by: &str) {
    let inserted = app.insert_block_unchecked(card, by, QUIET).await;
    inserted.expect("a card made");
}

/// A course the owner makes in the workspace of their space by its route, with a chapter
/// and a unit below it.
async fn a_course_of(owner: &Client, store: &Store, workspace: &str) -> (Container, Block, Block) {
    let courses = format!("/w/{workspace}/courses");
    let course = json!({"title": secret("course"), "visibility": "private"});
    let course = made(owner, &courses, &course).await;
    let course: Container = serde_json::from_value(course).expect("the course");
    let units = format!("{courses}/{}/units", course.id);
    let chapter = json!({"kind": "chapter", "title": secret("chapter")});
    let chapter = id_of(&made(owner, &units, &chapter).await);
    let unit = json!({"parentId": chapter, "title": secret("unit")});
    let unit = id_of(&made(owner, &units, &unit).await);
    let chapter = store.get_block(&chapter).await.expect("the chapter");
    let unit = store.get_block(&unit).await.expect("the unit");
    (course, chapter, unit)
}

/// A diary the owner makes in the workspace of their space by its route, and the entry
/// of a day of it, whose weather and body have the word (the body is what a search of
/// bodies reads of an entry).
async fn a_diary_of(owner: &Client, store: &Store, workspace: &str) -> (Container, Block) {
    let diaries = format!("/w/{workspace}/diaries");
    let diary = made(owner, &diaries, &json!({"title": secret("diary")})).await;
    let diary: Container = serde_json::from_value(diary).expect("the diary");
    let entries = format!("{diaries}/{}/entries", diary.id);
    let written = json!({"date": "2024-02-29", "weather": secret("weather")});
    let entry = made(owner, &entries, &written).await;
    let entry_id = id_of(&entry);
    let said = secret("entry");
    let body = json!({"readAt": entry["updatedAt"], "body": {
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": said}]}],
    }});
    let written = owner.patch(&format!("{entries}/{entry_id}"), &body).await;
    written.check_ok();
    let entry = store.get_block(&entry_id).await.expect("the entry");
    (diary, entry)
}

/// Takes the account out of the organization of the test server.
async fn take_out(ts: &TestServer, client: &Client) -> String {
    let user_id = client.me().await.id;
    for table in ["workspace_members", "organization_members"] {
        let statement = format!("DELETE FROM {table} WHERE user_id = '{user_id}'");
        let done = ts.app.store().execute_unchecked(&statement).await;
        done.expect("the account leaves the organization");
    }
    user_id
}

async fn works_in(store: &Store, workspace_id: &str, user_id: &str, role: WorkspaceRole) {
    let added = store
        .add_workspace_member(workspace_id, user_id, role)
        .await;
    added.expect("a member of the workspace");
}

/// An account that is a guest of the root workspace and nothing else in the
/// organization.
async fn a_guest(ts: &TestServer) -> Client {
    let guest = ts.add_user("space-guest").await;
    let guest_id = take_out(ts, &guest).await;
    let root = ROOT_WORKSPACE_ID;
    works_in(ts.app.store(), root, &guest_id, WorkspaceRole::Guest).await;
    guest
}

/// An account that administers another organization, and the workspace of that one.
async fn an_administrator_elsewhere(ts: &TestServer) -> (Client, String) {
    let client = ts.add_user("admin-elsewhere").await;
    let user_id = take_out(ts, &client).await;
    let workspace = Workspace {
        id: new_id(),
        ..Workspace::default()
    };
    let store = ts.app.store();
    let org_id = store.create_organization("Elsewhere", &workspace).await;
    let org_id = org_id.expect("another organization");
    let theirs = store.for_org(&org_id).expect("an identifier");
    let administrator = format!(
        "INSERT INTO organization_members (org_id, user_id, role, created_at) \
         VALUES ('{org_id}', '{user_id}', 'admin', {})",
        time_sql(1)
    );
    let inserted = theirs.execute_unchecked(&administrator).await;
    inserted.expect("its administrator");
    works_in(&theirs, &workspace.id, &user_id, WorkspaceRole::Admin).await;
    // A board of theirs: the search of bodies asks the database for who reads one.
    let mut board = a_board(&workspace.id, OPEN, String::new());
    store_as_admin(&theirs, &mut board, &user_id).await;
    (client, workspace.id)
}

/// What was reached that should not have been, a line for each.
#[derive(Default)]
struct Violations(Vec<String>);

impl Violations {
    /// Holds the answer about the space to `status` and to the answer about nothing.
    fn compare(
        &mut self,
        asked: &str,
        status: StatusCode,
        hidden: &ApiResponse,
        absent: &ApiResponse,
    ) {
        let (is, wants) = (answer(hidden), answer(absent));
        if hidden.status != status || is != wants {
            self.0
                .push(format!("{asked}: hidden={is:?}, absent={wants:?}"));
        }
    }

    /// Asks for `path`, whose answer names nothing of the space, and returns it.
    async fn read(&mut self, client: &Client, space: &Space, path: &str) -> ApiResponse {
        let found = client.get(path).await;
        if space.named_in(&found.text()) {
            self.0.push(format!("GET {path}: {}", found.text()));
        }
        found
    }

    /// Takes what else was found, each line under who asked.
    fn take(&mut self, who: &str, found: Vec<String>) {
        self.0
            .extend(found.into_iter().map(|found| format!("{who}: {found}")));
    }

    #[track_caller]
    fn none(self, what: &str) {
        assert!(self.0.is_empty(), "{what}:\n{}", self.0.join("\n"));
    }

    /// Asks every operation under `/org/{orgId}` about the space and about nothing, and,
    /// where the path names a workspace too, about the space's workspace under the
    /// organization the asker is in: the answers must be the same, and none a success.
    /// The operations come from the contract.
    async fn organization_routes(&mut self, client: &Client, space: &Space, own_org: &str) {
        let contract: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/openapi.json"
        )))
        .expect("the contract");
        let mut asked = 0;
        for (template, methods) in contract["paths"].as_object().expect("paths") {
            let Some(rest) = template.strip_prefix("/api/v1/org/{orgId}") else {
                continue;
            };
            let rest = rest.replace("{workspaceId}", "{workspace}");
            // The organization and the workspace the path names: of the space, of nothing,
            // and the space's workspace as one of the asker's organization.
            let (org, workspace) = (&*space.workspace.org_id, &*space.workspace.id);
            let mut pairs = vec![((org, workspace), (UNKNOWN_ID, UNKNOWN_ID))];
            if rest.contains("{workspace}") {
                pairs.push(((own_org, workspace), (own_org, UNKNOWN_ID)));
            }
            for (method, operation) in methods.as_object().expect("operations") {
                let Some(operation) = operation["operationId"].as_str() else {
                    continue;
                };
                let method: Method = method.to_uppercase().parse().expect("an HTTP method");
                // A body the operation takes, so that what answers is not its reading.
                let body = match operation {
                    "patchOrganization" | "createOrgWorkspace" | "renameOrgWorkspace" => {
                        json!({"name": "renamed"})
                    }
                    "putOrgRole" => json!({"role": "member"}),
                    "putOidcProvider" => {
                        json!({"issuer": "https://provider.example", "clientId": "client"})
                    }
                    _ => json!({}),
                };
                for (hidden, absent) in &pairs {
                    let ask = async |(org, workspace): (&str, &str)| {
                        let rest = fill_with_nothing(&rest.replace("{workspace}", workspace));
                        let request = client.request(method.clone(), &format!("/org/{org}{rest}"));
                        Client::send(request.json(&body)).await
                    };
                    let (hidden, absent) = (ask(*hidden).await, ask(*absent).await);
                    asked += 1;
                    let named = format!("{operation} ({method} {template})");
                    self.compare(&named, StatusCode::NOT_FOUND, &hidden, &absent);
                }
            }
        }
        assert!(asked >= 10, "the contract was read: {asked} requests");
    }

    /// What the searches, the lists, the references, the archive and the audit log of a
    /// workspace the asker works in say of the space: nothing. The space's owner is asked
    /// the same under a workspace they share with the others: what is of the space is
    /// found in the space, on a database without a wall between organizations as on one
    /// with it.
    async fn what_is_found(&mut self, client: &Client, space: &Space, workspace: &str) {
        // The search of bodies: the space's card, entry and unit hold the word asked for,
        // in the database the search reads.
        let path = format!("/w/{workspace}/search?q={SECRET}");
        let found = self.read(client, space, &path).await;
        if found.status != StatusCode::OK {
            self.0.push(format!("GET {path}: {}", found.text()));
        }
        for rest in [
            &*format!("boards/search?q={SECRET}"),
            &format!("references/search?q={SECRET}"),
            "graph",
            &format!("graph?containerId={}", space.board.id),
            "boards",
            "wikis",
            "diaries",
            "courses",
            "learning/today",
            "entry",
            "audit",
        ] {
            let path = format!("/w/{workspace}/{rest}");
            self.read(client, space, &path).await;
        }
        // A reference names its block by the identifier alone: one of the space resolves
        // to what one of nothing does.
        let path = format!("/w/{workspace}/references/resolve");
        let (card, page, entry) = (&space.card.id, &space.page.id, &space.entry.id);
        let (board, unit, chapter) = (&space.board.id, &space.unit.id, &space.chapter.id);
        let named = [card, page, board, entry, unit, chapter];
        let hidden = client.post(&path, &named).await;
        let absent = client.post(&path, &[UNKNOWN_ID; 6]).await;
        if hidden.text().contains(SECRET) || hidden.status != absent.status {
            let (hidden, absent) = (answer(&hidden), answer(&absent));
            self.0
                .push(format!("POST {path}: hidden={hidden:?}, absent={absent:?}"));
        }
        let path = format!("/w/{workspace}/archive/export");
        let archive = client.get(&path).await;
        if archive.status == StatusCode::OK {
            for (name, bytes) in archive_entries(&archive.body) {
                if space.named_in(&name) || space.named_in(&String::from_utf8_lossy(&bytes)) {
                    self.0.push(format!("GET {path}: the entry {name}"));
                }
            }
        }
    }

    async fn resources(&mut self, client: &Client, space: &Space, workspace: &str) {
        let found = compare_resource_routes(client, workspace, &space.items()).await;
        self.0.extend(found);
    }

    /// Everything one asker is asked through the routes, and what the lists that are the
    /// asker's own, and those of the organization they work in, which its administrators
    /// read, say of the space: nothing.
    async fn routes(
        &mut self,
        (who, asker): (&str, Asker),
        client: &Client,
        space: &Space,
        workspace: &str,
    ) {
        let user_id = client.me().await.id;
        let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
        let own_org = listed.iter().find(|listed| listed.kind == OrgKind::Shared);
        let own_org = own_org.map_or(UNKNOWN_ID, |workspace| &workspace.org_id);
        let mut found = Self::default();
        let hidden = &space.workspace.id;
        found.0 = compare_workspace_routes(client, &user_id, asker, hidden).await;
        found.resources(client, space, workspace).await;
        found.organization_routes(client, space, own_org).await;
        found.what_is_found(client, space, workspace).await;
        found.read(client, space, "/users/me/workspaces").await;
        for rest in ["", "/workspaces", "/members", "/audit"] {
            let path = format!("/org/{own_org}{rest}");
            found.read(client, space, &path).await;
        }
        self.take(who, found.0);
    }

    /// Without a session every route of a workspace answers for the space as for nothing,
    /// and a public link of another board opens nothing of it.
    async fn without_a_session(&mut self, ts: &TestServer, space: &Space, token: &str) {
        let anonymous = ts.anonymous();
        for (method, suffix, operation) in refusing_routes() {
            let suffix = fill_with_nothing(suffix);
            let ask = async |workspace: &str| {
                let method = method.parse().expect("an HTTP method");
                let path = format!("/w/{workspace}{suffix}");
                Client::send(anonymous.request(method, &path).json(&json!({}))).await
            };
            let (hidden, absent) = (ask(&space.workspace.id).await, ask(UNKNOWN_ID).await);
            let asked = format!("{operation} without a session");
            self.compare(&asked, StatusCode::UNAUTHORIZED, &hidden, &absent);
        }
        for suffix in ["", "/blocks", "/cards", "/pages", "/units"] {
            let ask = async |container: &str| {
                let path = format!("/shared/{container}{suffix}?readToken={token}");
                anonymous.get(&path).await
            };
            for hidden in [&space.board.id, &space.page.container_id, &space.course.id] {
                let (hidden, absent) = (ask(hidden).await, ask(UNKNOWN_ID).await);
                let asked = format!("/shared{suffix} with the link of another board");
                self.compare(&asked, StatusCode::NOT_FOUND, &hidden, &absent);
            }
        }
    }

    /// The answers of a session whose account waits to be deleted: for the space as for
    /// nothing, and no success.
    async fn for_who_waits(&mut self, client: &Client, space: &Space) {
        for suffix in ["", "/boards", "/courses", "/archive/export", "/audit"] {
            let hidden = client.get(&space.at(suffix)).await;
            let absent = client.get(&format!("/w/{UNKNOWN_ID}{suffix}")).await;
            let asked = format!("GET {suffix} as an account that waits");
            self.compare(&asked, StatusCode::UNAUTHORIZED, &hidden, &absent);
        }
    }

    /// What a connection of `client` is told of a change in the space: nothing.
    async fn told(&mut self, client: &Client, space: &Space) {
        let mut socket = client.connect_websocket().await;
        let told = told_of_a_change(space, &mut socket).await;
        self.take("told over the websocket", told);
    }
}

/// The session reaches what is in the space, as its owner's does that opens it: the
/// table would hold of a space that is not there too.
async fn check_reached_by(space: &Space, client: &Client) {
    let ok = async |client: &Client, rest: &str| {
        let read = client.get(&space.at(rest)).await;
        read.check_ok();
        read
    };
    let holds = |read: &ApiResponse, parts: &[&str], what: &str| {
        let text = read.text();
        let all = parts.iter().all(|part| text.contains(part));
        assert!(all, "{what}: {text}");
    };
    let (card, entry, unit) = (&*space.card.id, &*space.entry.id, &*space.unit.id);
    ok(client, "").await;
    let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    assert!(listed.contains(&space.workspace), "{listed:?}");
    let boards: Vec<Container> = ok(client, "/boards").await.json();
    let has_the_board = boards.iter().any(|board| board.id == space.board.id);
    assert!(has_the_board, "the owner lists the board: {boards:?}");
    let found = ok(client, &format!("/boards/search?q={SECRET}")).await;
    holds(&found, &[&space.board.id], "the search of boards");
    let archive = archive_entries(&ok(client, "/archive/export").await.body);
    let has = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains(SECRET);
    let has_the_board = archive.iter().any(|(_, bytes)| has(bytes));
    assert!(has_the_board, "the owner's archive has the board");
    let (board, file) = (&space.board.id, &space.file);
    ok(client, &format!("/containers/{board}/files/{file}")).await;
    let audit = ok(client, "/audit").await;
    holds(&audit, &[&space.managed.id], "the space's audit log");
    let found = ok(client, &format!("/search?q={SECRET}")).await;
    holds(&found, &[card, entry, unit], "the search of bodies");
    let courses: Vec<Container> = ok(client, "/courses").await.json();
    assert_eq!(courses, std::slice::from_ref(&space.course), "its courses");
    let units = format!("/courses/{}/units", space.course.id);
    let tree = ok(client, &units).await;
    holds(&tree, &[&space.chapter.id, unit], "the units of the course");
    let read = ok(client, &format!("{units}/{unit}")).await;
    holds(&read, &[SECRET], "the unit");
    let owner = &space.owner;
    let diaries: Vec<Container> = ok(owner, "/diaries").await.json();
    assert_eq!(diaries, std::slice::from_ref(&space.diary), "its diaries");
    let diary = &space.diary.id;
    let read = ok(owner, &format!("/diaries/{diary}/entries/{entry}")).await;
    holds(&read, &[SECRET], "the entry");
    let named = json!([card, space.page.id, unit]);
    let resolved = owner.post(&space.at("/references/resolve"), &named).await;
    resolved.check_ok();
    holds(&resolved, &[SECRET, card, unit], "the references resolved");
}

/// A server with the space of a new member, whose card, entry and unit hold the word
/// every search asks for: what a search answers is what the server lets through.
async fn a_server_with_a_space() -> (TestServer, Space) {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let space = Space::of_a_new_member(&ts).await;
    (ts, space)
}

fn a_member(container_id: &str, user_id: &str, role: ContainerRole) -> ContainerMember {
    ContainerMember {
        container_id: container_id.to_owned(),
        user_id: user_id.to_owned(),
        role,
        synthetic: false,
        inherited_role: None,
    }
}

/// A board under the root workspace that `clients` read: without one their search of
/// bodies is answered before the database is asked.
async fn a_board_read_by(ts: &TestServer, clients: &[&Client]) {
    let board = ts.create_board(ROOT_WORKSPACE_ID, PRIVATE).await;
    for client in clients {
        let member = a_member(&board.id, &client.me().await.id, ContainerRole::Viewer);
        let saved = ts.app.store().save_member(&member).await;
        saved.expect("a viewer of the board");
    }
}

/// Asks for the account to be deleted, which waits from then on.
async fn ask_for_deletion(client: &Client, username: &str) {
    let account = json!({"username": username, "password": PASSWORD});
    client.post("/users/me/deletion", &account).await.check_ok();
}

/// Nobody but its owner reaches anything of a space through a route: every operation
/// of a workspace, every operation that names a thing under a workspace of the
/// asker's, every operation of an organization, and what the asker's own searches,
/// lists, archive and audit log say. The owner too finds nothing of it under another
/// workspace they work in, on a database without a wall as on one with.
#[tokio::test]
async fn nobody_but_its_owner_reaches_a_space_by_a_route() {
    let (ts, space) = a_server_with_a_space().await;
    check_reached_by(&space, &space.owner).await;
    let root = ROOT_WORKSPACE_ID;
    let guest = a_guest(&ts).await;
    a_board_read_by(&ts, &[&ts.client2, &guest, &space.owner]).await;
    let mut violations = Violations::default();
    for (who, asker, client) in [
        ("the administrator", Asker::Outsider, &ts.client),
        ("a member of the organization", Asker::Outsider, &ts.client2),
        ("a guest of the organization", Asker::GuestElsewhere, &guest),
    ] {
        let who = (who, asker);
        violations.routes(who, client, &space, root).await;
    }
    let mut under_root = Violations::default();
    under_root.resources(&space.owner, &space, root).await;
    under_root.what_is_found(&space.owner, &space, root).await;
    violations.take("the owner under another workspace", under_root.0);

    let shared = ts.create_board(root, PRIVATE).await;
    let token = ts.share(&shared.id).await;
    violations.without_a_session(&ts, &space, &token).await;

    let waiting = ts.add_user("space-leaver").await;
    ask_for_deletion(&waiting, "space-leaver").await;
    violations.for_who_waits(&waiting, &space).await;

    let (elsewhere, workspace) = an_administrator_elsewhere(&ts).await;
    let who = ("an administrator of another organization", Asker::Outsider);
    violations.routes(who, &elsewhere, &space, &workspace).await;

    check_reached_by(&space, &space.owner).await;
    ts.teardown().await;
    violations.none("something of a space is reached by somebody else");
}

/// What a socket is sent within a moment, as text.
async fn heard(socket: &mut WebSocket) -> Vec<String> {
    let mut messages = Vec::new();
    while let Ok(Some(Ok(message))) = tokio::time::timeout(MOMENT, socket.next()).await {
        if let Message::Text(text) = message {
            messages.push(text.to_string());
        }
    }
    messages
}

/// Reads text frames until `done` says so of those that came, or [`SOON`] is over: under
/// the parallel load of the tests an answer can come later than the quiet of [`heard`].
async fn heard_until(socket: &mut WebSocket, done: impl Fn(&[String]) -> bool) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + SOON;
    let mut messages = Vec::new();
    while !done(&messages) {
        match tokio::time::timeout_at(deadline, socket.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => messages.push(text.to_string()),
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
    }
    messages
}

/// What `socket` is answered with: its first text frame, waited for, and what follows it
/// as [`heard`] reads it. Nothing, if no answer comes.
async fn answered(socket: &mut WebSocket) -> Vec<String> {
    let mut messages = heard_until(socket, |messages| !messages.is_empty()).await;
    if !messages.is_empty() {
        messages.extend(heard(socket).await);
    }
    messages
}

async fn command(socket: &mut WebSocket, command: &Value) {
    let sent = socket.send(Message::Text(command.to_string().into())).await;
    sent.expect("the command is sent");
}

/// Sends the commands, and takes away what they are answered with.
async fn follow(space: &Space, socket: &mut WebSocket, commands: &[Value]) {
    for each in commands {
        command(socket, each).await;
    }
    carried_out(space.app.ws(), socket).await;
    heard(socket).await;
}

fn is_told_of(told: &[String], id: &str) -> bool {
    told.iter().any(|message| message.contains(id))
}

/// The room of the entry's body opens to the owner, and to nobody else: who asks for it
/// is refused as who asks for the room of nothing, under either workspace.
async fn check_the_room_of_the_entry(
    space: &Space,
    sockets: &mut [WebSocket],
    owner: &mut WebSocket,
) {
    let workspace = &space.workspace.id;
    let rooms = [&space.entry.id, &space.unit.id];
    let join = async |socket: &mut WebSocket, workspace: &str, id: &str| {
        let join = json!({"type": "joinDoc", "workspaceId": workspace, "cardId": id});
        command(socket, &join).await;
        answered(socket).await.join("\n")
    };
    for (index, socket) in sockets.iter_mut().enumerate() {
        for under in [workspace.as_str(), ROOT_WORKSPACE_ID] {
            for room in rooms {
                let hidden = join(socket, under, room).await.replace(room, "ID");
                let absent = join(socket, under, UNKNOWN_ID).await;
                let absent = absent.replace(UNKNOWN_ID, "ID");
                assert!(
                    hidden == absent && hidden.contains("docRefused"),
                    "connection {index} asks for room {room} under {under}: {hidden}, {absent}"
                );
            }
        }
    }
    for room in rooms {
        let joined = join(owner, workspace, room).await;
        let refused = joined.is_empty() || joined.contains("docRefused");
        assert!(!refused, "the owner joins the room of {room}: {joined:?}");
    }
    let refused = join(owner, workspace, &space.chapter.id).await;
    assert!(refused.contains("docRefused"), "no room: {refused}");
}

/// A change in a space is told to its owner's connection and to no other: not to an
/// administrator of the organization who asks to follow the space's workspace or its
/// card, with or without the link of another board, and not to who asks without a
/// session.
#[tokio::test]
async fn a_change_in_a_space_is_told_to_its_owner_alone() {
    let (ts, space) = a_server_with_a_space().await;
    let shared = ts.create_board(ROOT_WORKSPACE_ID, PRIVATE).await;
    let token = ts.share(&shared.id).await;
    let workspace = &space.workspace.id;

    let mut owner = space.owner.connect_websocket().await;
    let admin = ts.client.connect_websocket().await;
    let member = ts.client2.connect_websocket().await;
    let nobody = ts.anonymous().as_browser().connect_websocket().await;
    let mut sockets = [admin, member, nobody];
    let (card, entry, unit) = (&space.card.id, &space.entry.id, &space.unit.id);
    let blocks = json!([card, entry, unit, space.chapter.id]);
    let mut commands = Vec::new();
    for (workspace, token) in [
        (workspace.as_str(), None),
        (workspace, Some(&token)),
        (ROOT_WORKSPACE_ID, Some(&token)),
    ] {
        commands.push(json!({"type": "subscribeWorkspace", "workspaceId": workspace}));
        let mut subscribe =
            json!({"type": "subscribeBlocks", "workspaceId": workspace, "blockIds": blocks});
        if let Some(token) = token {
            subscribe["readToken"] = json!(token);
        }
        commands.push(subscribe);
    }
    for socket in sockets.iter_mut().chain([&mut owner]) {
        follow(&space, socket, &commands).await;
    }

    let (card_id, made) = make_space_changes(&space).await;
    let expected = [&card_id, entry, &made, unit];
    let all = |told: &[String]| expected.iter().all(|id| is_told_of(told, id));
    let told = heard_until(&mut owner, all).await;
    assert!(all(&told), "the owner is told of {expected:?}: {told:?}");
    for (index, socket) in sockets.iter_mut().enumerate() {
        let told = heard(socket).await;
        let named = told.iter().any(|message| space.named_in(message));
        let named = named || is_told_of(&told, &made);
        assert!(!named, "connection {index} is told of the space: {told:?}");
    }

    check_the_room_of_the_entry(&space, &mut sockets, &mut owner).await;
    ts.teardown().await;
}

/// Inserts a card, changes and adds diary entries, and patches the unit of `space`.
/// Returns the card and the entry that were added.
async fn make_space_changes(space: &Space) -> (String, String) {
    let card = space.insert_card("told").await;
    space.changes_are_told().await;
    let owner = &space.owner;
    let entries = space.at(&format!("/diaries/{}/entries", space.diary.id));
    let place = json!({"place": secret("place")});
    let entry = format!("{entries}/{}", space.entry.id);
    owner.patch(&entry, &place).await.check_ok();
    let added = id_of(&made(owner, &entries, &json!({"date": "2024-03-01"})).await);
    let (course, unit) = (&space.course.id, &space.unit.id);
    let unit = space.at(&format!("/courses/{course}/units/{unit}"));
    let title = json!({"title": secret("unit edited")});
    owner.patch(&unit, &title).await.check_ok();
    space.changes_are_told().await;
    (card.id, added)
}

/// No mail names anything of a space. The mail the server sends is of invitations, of
/// passwords, of addresses and of the operator's, and none of it carries what a
/// workspace holds: with a space filled, the invitation an administrator of the
/// organization mails and the mail that recovers the owner's password arrive and name
/// nothing of the space, and the space itself mails nobody an invitation.
#[tokio::test]
async fn no_mail_names_anything_of_a_space() {
    let smtp = FakeSmtp::start_on(0).await;
    let setup = Setup::native().smtp(smtp.settings());
    let ts = setup.start().await.init_basic().await;
    let space = Space::of_a_new_member(&ts).await;
    let member = json!({"role": "member"});
    let invitations = format!("/w/{ROOT_WORKSPACE_ID}/invitations");
    let link = ts.client.post(&invitations, &member).await.value();
    let mailed = json!({"token": link["token"], "recipients": ["newcomer@sample.com"]});
    let mail = format!("{invitations}/mail");
    ts.client.post(&mail, &mailed).await.check_no_content();
    let (forgotten, anonymous) = (json!({"email": OWNERS_ADDRESS}), ts.anonymous());
    let asked = anonymous.post("/password-reset/request", &forgotten).await;
    asked.check_no_content();

    // From the space nobody is invited, by a link of its own or by another's.
    let own = space.at("/invitations");
    space.owner.post(&own, &member).await.check_not_found();
    let sent = space.owner.post(&format!("{own}/mail"), &mailed).await;
    sent.check_not_found();

    // Both have arrived, and whatever else was sent by the time nothing is under way.
    smtp.received(2).await;
    assert!(ts.app.finish_background(SOON).await);
    let letters = smtp.messages().await;
    let mut recipients: Vec<&str> = letters.iter().map(|letter| &*letter.recipient).collect();
    recipients.sort_unstable();
    assert_eq!(recipients, ["newcomer@sample.com", OWNERS_ADDRESS]);
    for letter in &letters {
        let (decoded, to) = (&letter.decoded, &letter.recipient);
        let names_it = space.named_in(decoded) || space.named_in(&letter.message);
        assert!(!names_it, "the mail to {to} names the space");
    }
    smtp.stop().await;
}

/// Makes a card of `space` titled with the secret, changes it, and deletes it; writes the
/// entry of another day and gives the first a mood; adds a unit and changes it.
async fn change_everything_in(space: &Space) {
    let titled = |title: &str| BlockPatch {
        title: Some(secret(title)),
        ..BlockPatch::default()
    };
    let (app, owner) = (&space.app, &space.owner_id);
    let reach = async |id: &str| app.reach(owner, id).await.expect("one of the space");
    let card = space.insert_card("posted").await;
    space.patch(&card.id, &titled("changed"), QUIET).await;
    let deleted = app.delete_block_unchecked(&card.id, owner, QUIET).await;
    deleted.expect("the card is deleted");

    let day = "2024-03-01";
    let written = fvoci_model::NewDiaryEntry {
        date: day.to_owned(),
        mood: None,
        weather: secret("posted"),
        place: String::new(),
    };
    let (diary, day) = (reach(&space.diary.id).await, day.parse().expect("a day"));
    let made = app.create_diary_entry(&diary, day, written).await;
    made.expect("an entry of the space");
    space.set_a_mood().await;

    let new_unit = fvoci_model::NewUnit {
        title: secret("webhook unit"),
        ..fvoci_model::NewUnit::default()
    };
    let course = reach(&space.course.id).await;
    let unit = app.create_unit(&course, &new_unit).await.expect("a unit");
    let (changed, telling) = (titled("unit changed"), ChangeNotification::Send);
    space.patch(&unit.id, &changed, telling).await;
}

/// A key to seal the secrets of webhooks with, and leave to post to a loopback
/// receiver.
fn with_webhooks(config: &mut fvoci_server::config::Configuration) {
    use base64::Engine as _;
    let key = base64::engine::general_purpose::STANDARD.encode([9_u8; 32]);
    let key = fvoci_server::auth::sealed::SecretKey::from_base64(&key);
    config.secret_key = Some(key.expect("a key"));
    config.webhooks.webhook_allow_private_addresses = true;
}

async fn receive(
    axum::extract::State(sender): axum::extract::State<mpsc::Sender<Value>>,
    axum::Json(block): axum::Json<Value>,
) -> axum::http::StatusCode {
    sender.send(block).await.expect("the test receiver is open");
    axum::http::StatusCode::NO_CONTENT
}

/// The server operator's webhooks are posted the changes of the organizations people
/// work in, and nothing of a space: a card made there, changed and deleted is posted
/// nowhere, and the card made in the organization after it is the first the receiver
/// gets.
#[tokio::test]
async fn nothing_of_a_space_is_posted_to_a_webhook() {
    let setup = Setup::native().configure(with_webhooks);
    let ts = setup.start().await.init_basic().await;
    let space = Space::of_a_new_member(&ts).await;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await;
    let listener = listener.expect("a receiver");
    let address = listener.local_addr().expect("its address");
    let (sender, mut received) = mpsc::channel(16);
    let router = Router::new().route("/hook", axum::routing::post(receive));
    let router = router.with_state(sender);
    let (stop, stopped) = oneshot::channel();
    let serving = tokio::spawn(async move {
        let served = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = stopped.await;
        });
        served.await.expect("the receiver serves");
    });
    let events = "card.created card.updated card.deleted comment.added form.submitted \
member.joined member.left";
    let events: Vec<&str> = events.split(' ').collect();
    let endpoint = json!({"url": format!("http://{address}/hook"), "events": events});
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let root = workspaces.iter().find(|w| w.id == ROOT_WORKSPACE_ID);
    let org_id = &root.expect("the organization").org_id;
    made(&ts.client, &format!("/org/{org_id}/webhooks"), &endpoint).await;
    // Nobody administers a space: its owner registers no endpoint of it.
    let space_org = space.app.store().tenant().org_id().expect("the space");
    let own = format!("/org/{space_org}/webhooks");
    space.owner.post(&own, &endpoint).await.check_not_found();
    change_everything_in(&space).await;

    let board = ts.create_board(ROOT_WORKSPACE_ID, PRIVATE).await;
    let mut open = a_card(&board.id, "posted".to_owned());
    let in_org = ts.app.scoped(Tenant::org(org_id).expect("an organization"));
    insert(&in_org, &mut open, &ts.client.me().await.id).await;
    assert!(ts.app.finish_background(SOON).await);
    fvoci_server::app::tend_webhooks(&ts.app).await;
    let mut heard = Vec::new();
    while let Ok(Some(body)) = tokio::time::timeout(MOMENT, received.recv()).await {
        heard.push(body);
    }
    // The new member joined the organization before the endpoint was registered:
    // what is heard is the organization's card, and nothing of the space.
    let mut cards = heard.iter().filter(|body| body["type"] != "member.joined");
    let card = cards.next().map(|card| &card["data"]["cardId"]);
    assert_eq!(card, Some(&json!(open.id)), "{heard:?}");
    assert_eq!(cards.next(), None, "{heard:?}");
    let text = serde_json::to_string(&heard).expect("JSON");
    assert!(!space.named_in(&text), "{text}");
    let _ = stop.send(());
    serving.await.expect("the receiver stops");
    ts.teardown().await;
}

/// While the account of a space waits to be deleted, the public links of the space
/// open nothing, as links that are not there, and who followed a board by one is
/// told no more of it; the links open again if the account takes the deletion back.
#[tokio::test]
async fn the_links_of_a_space_are_closed_while_its_account_waits() {
    let (ts, space) = a_server_with_a_space().await;
    let token = space.share(&space.board).await;
    let course_token = space.share(&space.course).await;
    let (board, course, unit) = (&space.board.id, &space.course.id, &space.unit.id);
    let paths = [
        format!("/shared/{board}?readToken={token}"),
        format!("/shared/{board}/cards?readToken={token}"),
        format!("/shared/{course}?readToken={course_token}"),
        format!("/shared/{course}/units?readToken={course_token}"),
        format!("/shared/{course}/units/{unit}?readToken={course_token}"),
    ];
    let anonymous = ts.anonymous();
    for path in &paths {
        let read = anonymous.get(path).await;
        read.check_ok();
        for hidden in [&space.owner_id, &space.workspace.id] {
            assert!(!read.text().contains(hidden), "{hidden} is hidden");
        }
    }

    let mut reader = anonymous.as_browser().connect_websocket().await;
    let subscribe = json!({
        "type": "subscribeBlocks", "workspaceId": space.workspace.id,
        "blockIds": [space.card.id], "readToken": token,
    });
    command(&mut reader, &subscribe).await;
    carried_out(space.app.ws(), &mut reader).await;
    let hears_of_the_card = async |reader: &mut WebSocket| {
        let hub = space.app.ws();
        hub.broadcast_block_change(&space.workspace.id, &space.card)
            .await;
        is_told_of(&heard(reader).await, &space.card.id)
    };
    assert!(hears_of_the_card(&mut reader).await, "a reader is told");

    // The revisions of the organization and of the space.
    let revisions = async || {
        let organization = ts.app.store().visibility_version().await;
        (organization, space.app.store().visibility_version().await)
    };
    let before = revisions().await;
    ask_for_deletion(&space.owner, OWNER).await;
    let waiting = revisions().await;
    assert_eq!(waiting.0, before.0, "the organization's does not move");
    assert_ne!(waiting.1, before.1, "the own space's does");
    let absent = format!("/shared/{UNKNOWN_ID}?readToken={token}");
    let absent = anonymous.get(&absent).await;
    for path in &paths {
        let closed = anonymous.get(path).await;
        closed.check_not_found();
        assert_eq!(answer(&closed), answer(&absent));
    }
    heard(&mut reader).await;
    assert!(!hears_of_the_card(&mut reader).await, "it is told no more");

    // The account takes the deletion back by signing in: the link opens as before.
    let mut back = ts.anonymous();
    let signed_in = back.login(OWNERS_ADDRESS, PASSWORD).await;
    assert!(signed_in.status.is_success(), "{}", signed_in.text());
    back.delete("/users/me/deletion").await.check_no_content();
    let after = revisions().await;
    assert_eq!(after.0, waiting.0, "the organization's does not move");
    assert_ne!(after.1, waiting.1, "the own space's does again");
    for path in &paths {
        anonymous.get(path).await.check_ok();
    }
    ts.teardown().await;
}

/// Follows the workspace of the space and its card on the connection, makes a change
/// in the space as its owner, and returns what the connection is told of the space.
/// A connection of the owner's session follows the same and is told: an answer of
/// nothing is not that of a change nobody hears of.
async fn told_of_a_change(space: &Space, socket: &mut WebSocket) -> Vec<String> {
    let mut owners = space.owner.connect_websocket().await;
    let workspace = &space.workspace.id;
    let blocks = json!([space.card.id, space.entry.id]);
    let commands = [
        json!({"type": "subscribeWorkspace", "workspaceId": workspace}),
        json!({"type": "subscribeBlocks", "workspaceId": workspace, "blockIds": blocks}),
        json!({"type": "subscribeBlocks", "workspaceId": ROOT_WORKSPACE_ID, "blockIds": blocks}),
    ];
    for connection in [&mut owners, &mut *socket] {
        follow(space, connection, &commands).await;
    }
    let card = space.insert_card("told").await;
    space.set_a_mood().await;
    space.changes_are_told().await;
    let told = heard(&mut owners).await;
    for id in [&card.id, &space.entry.id] {
        assert!(is_told_of(&told, id), "the owner is told of {id}: {told:?}");
    }
    let mut told = heard(socket).await;
    told.retain(|message| space.named_in(message));
    told
}

/// A role on a board of a space opens nothing to an account that is not its owner. No
/// door of the server gives one: the owner who asks for a colleague on a board of
/// their space is refused, and no row is stored. A row that is there all the same,
/// past every door and with the highest role, on an open board and on a private one,
/// opens no route, no search, no list, no archive, no audit log and no change told:
/// who is no member of the space's workspace is not let into it.
#[tokio::test]
async fn a_role_on_a_board_of_a_space_opens_nothing_to_another_account() {
    let (ts, space) = a_server_with_a_space().await;
    let colleague = &ts.client2;
    let colleague_id = colleague.me().await.id;
    let boards = [&space.board.id, &space.managed.id];
    let rows = async || {
        let query = format!(
            "SELECT CAST(container_id AS TEXT) FROM container_members \
             WHERE user_id = '{colleague_id}' AND container_id IN ('{}', '{}')",
            boards[0], boards[1]
        );
        let store = ts.app.store().system();
        store.texts_unchecked(&query).await.expect("read").len()
    };
    for board in boards {
        let role = json!({"userId": colleague_id, "role": "admin"});
        let path = space.at(&format!("/containers/{board}/members"));
        // The owner puts nobody else on a board of their space.
        space.owner.post(&path, &role).await.check_bad_request();
    }
    assert_eq!(rows().await, 0, "and no door stored a row");
    for board in boards {
        let member = a_member(board, &colleague_id, ContainerRole::Admin);
        let planted = space.app.store().save_member(&member).await;
        planted.expect("a row past every door");
    }
    assert_eq!(rows().await, 2, "the rows are there");

    a_board_read_by(&ts, &[colleague]).await;
    let who = ("an account with a role on its boards", Asker::Outsider);
    let (mut violations, root) = (Violations::default(), ROOT_WORKSPACE_ID);
    violations.routes(who, colleague, &space, root).await;
    violations.told(colleague, &space).await;
    check_reached_by(&space, &space.owner).await;
    ts.teardown().await;
    violations.none("a role on a board of a space opens something of it");
}

/// A session of the account `user_id`, which signs in as `username` and has a
/// password, that was made through a provider: the account signs in once more, and the
/// session that comes of it is written down as a provider's, as the sign-in through
/// one stores it.
async fn a_provider_session_of(ts: &TestServer, user_id: &str, username: &str) -> Client {
    let store = ts.app.store().system();
    let texts = async |query: String| store.texts_unchecked(&query).await.expect("read");
    let of_root = "SELECT CAST(org_id AS TEXT) FROM workspaces WHERE id =";
    let org_id = &texts(format!("{of_root} '{ROOT_WORKSPACE_ID}'")).await[0];
    let of_user = "SELECT CAST(id AS TEXT) FROM sessions WHERE user_id =";
    let before = texts(format!("{of_user} '{user_id}'")).await.join("', '");
    let mut client = ts.anonymous();
    let signed_in = client.login(&ts.email_of(username).await, PASSWORD).await;
    assert!(signed_in.status.is_success(), "{}", signed_in.text());
    let provider = new_id();
    let statement = format!(
        "UPDATE sessions SET login_provider_id = '{provider}', login_org_id = '{org_id}', \
         login_issuer = 'https://provider.example', login_revision = 1, \
         login_subject = '{user_id}' \
         WHERE user_id = '{user_id}' AND CAST(id AS TEXT) NOT IN ('{before}')"
    );
    let changed = store.execute_unchecked(&statement).await;
    assert_eq!(changed.expect("written"), 1, "the new session alone");
    client
}

/// The same session once it gave the account's password, under its new cookie.
async fn having_confirmed_the_password(ts: &TestServer, session: &Client) -> Client {
    let password = json!({"password": PASSWORD});
    let confirmed = session.post("/users/me/password/confirm", &password).await;
    confirmed.check_no_content();
    ts.client_with_token(&confirmed.session_cookie().expect("its new cookie"))
}

/// What deleting the account comes to counts of what the space holds.
async fn counted_for_deletion(session: &Client) -> Value {
    let deletion: Value = session.get("/users/me/deletion").await.ok_json();
    deletion["organizations"][0]["boards"].clone()
}

/// The positive control of the closed space: a session that gave the account's
/// password reaches all that was closed to it for want of that. No workspace of its
/// list is closed so, the routes of the space answer it and none of them refuses the
/// session, what deleting the account comes to counts the space, and its connection is
/// told of a change there.
async fn check_a_confirmed_session_reaches_it(space: &Space, session: &Client) {
    let listed: Vec<UserWorkspace> = session.get("/users/me/workspaces").await.ok_json();
    let open = listed.iter().all(|workspace| !workspace.password_required);
    assert!(open, "nothing is closed to it: {listed:?}");
    check_reached_by(space, session).await;
    let counted = counted_for_deletion(session).await;
    assert_ne!(counted, Value::Null, "the space's boards are counted");
    let mut socket = session.connect_websocket().await;
    let told = told_of_a_change(space, &mut socket).await;
    assert!(!told.is_empty(), "its connection is told of the space");
    // Last, as some of these change the space: no session route under it asks for the
    // password any more, whatever else it answers a request of nothing. The one route a
    // device token alone opens answers every session the same 401.
    let routes = workspace_routes().filter(|(.., op)| *op != "searchLibrarySyncCards");
    for (method, suffix, operation) in routes {
        let method = method.parse().expect("an HTTP method");
        let path = space.at(&fill_with_nothing(suffix));
        let answered = Client::send(session.request(method, &path).json(&json!({}))).await;
        let refused = answered.status == StatusCode::UNAUTHORIZED;
        assert!(!refused, "{operation}: {:?}", answer(&answered));
    }
}

/// Once the account of a space has a password, a provider session opens nothing of the
/// space: every route asks for the password, cross-workspace lists and account deletion
/// omit it, and the websocket tells no change; once confirmed with the password it opens.
#[tokio::test]
async fn a_provider_session_opens_nothing_of_a_space_whose_account_has_a_password() {
    let (ts, space) = a_server_with_a_space().await;
    let token = space.share(&space.board).await;
    let by_provider = a_provider_session_of(&ts, &space.owner_id, OWNER).await;
    a_board_read_by(&ts, &[&by_provider]).await;
    let root = ROOT_WORKSPACE_ID;
    let mut violations = Violations::default();

    // The session is seen as a provider's: the space alone is listed as closed to it.
    let listed: Vec<UserWorkspace> = by_provider.get("/users/me/workspaces").await.ok_json();
    let closed = listed.iter().filter(|w| w.password_required);
    let closed: Vec<&String> = closed.map(|workspace| &workspace.id).collect();
    assert_eq!(closed, [&space.workspace.id], "{listed:?}");
    by_provider.get(&format!("/w/{root}")).await.check_ok();

    for (method, suffix, operation) in refusing_routes() {
        let path = space.at(&fill_with_nothing(suffix));
        let request = by_provider.request(method.parse().expect("an HTTP method"), &path);
        let refused = Client::send(request.json(&json!({}))).await;
        let says_why = *method != "HEAD" && *operation != "searchLibrarySyncCards";
        if refused.status != StatusCode::UNAUTHORIZED
            || (says_why && refused.error_reason() != "password_sign_in_required")
            || space.named_in(&refused.text())
        {
            violations
                .0
                .push(format!("{operation}: {:?}", answer(&refused)));
        }
    }
    for rest in [
        format!("/containers/{}/files/{}", space.board.id, space.file),
        "/archive/export".to_owned(),
        format!("/search?q={SECRET}"),
        format!("/boards/search?q={SECRET}"),
        "/audit".to_owned(),
    ] {
        let refused = by_provider.get(&space.at(&rest)).await;
        if refused.status != StatusCode::UNAUTHORIZED || space.named_in(&refused.text()) {
            violations
                .0
                .push(format!("GET {rest}: {:?}", answer(&refused)));
        }
    }
    violations.resources(&by_provider, &space, root).await;
    violations.what_is_found(&by_provider, &space, root).await;
    let found = by_provider.get("/users/me/deletion").await;
    found.check_ok();
    let (wiki, course) = (&space.page.container_id, &space.course.id);
    let boards = [&space.board.id, &space.managed.id, wiki, course];
    if boards.iter().any(|board| found.text().contains(*board)) {
        violations
            .0
            .push(format!("GET /users/me/deletion: {}", found.text()));
    }
    let counted = counted_for_deletion(&by_provider).await;
    assert_eq!(counted, Value::Null, "the space's boards are not counted");
    violations.told(&by_provider, &space).await;

    // What stays open: the link anybody reads, and the space to the password.
    let link = format!("/shared/{}?readToken={token}", space.board.id);
    ts.anonymous().get(&link).await.check_ok();
    check_reached_by(&space, &space.owner).await;

    // The session that was refused all of that gives the password, and reaches it.
    let confirmed = having_confirmed_the_password(&ts, &by_provider).await;
    confirmed.get(&format!("/w/{root}")).await.check_ok();
    check_a_confirmed_session_reaches_it(&space, &confirmed).await;
    ts.teardown().await;
    violations.none("a provider's session reaches something of a space that takes the password");
}

/// What a session confirmed is its own account's password, and opens that account's
/// own space: to the space of another account it is the session of somebody who is
/// not its owner, as it was. A colleague's session made through a provider that gave
/// the colleague's password reaches the colleague's space, and of the owner's no
/// route, no search, no list, no archive, no audit log and no change told.
#[tokio::test]
async fn a_confirmed_password_opens_nothing_of_the_space_of_another_account() {
    let (ts, space) = a_server_with_a_space().await;
    let colleague_id = ts.client2.me().await.id;
    let by_provider = a_provider_session_of(&ts, &colleague_id, USER2_USERNAME).await;
    let confirmed = having_confirmed_the_password(&ts, &by_provider).await;
    let listed: Vec<UserWorkspace> = confirmed.get("/users/me/workspaces").await.ok_json();
    let own = listed.last().expect("the list is never empty");
    assert_eq!(own.kind, OrgKind::Personal, "{listed:?}");
    assert!(!own.password_required, "its own space is open: {own:?}");
    confirmed.get(&format!("/w/{}", own.id)).await.check_ok();

    a_board_read_by(&ts, &[&confirmed]).await;
    let who = ("a colleague who confirmed their password", Asker::Outsider);
    let (mut violations, root) = (Violations::default(), ROOT_WORKSPACE_ID);
    violations.routes(who, &confirmed, &space, root).await;
    violations.told(&confirmed, &space).await;
    check_reached_by(&space, &space.owner).await;
    ts.teardown().await;
    violations.none("a confirmed password opens something of another account's space");
}

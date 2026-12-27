//! An organization that takes no password, against the fake provider of the tests:
//! which sessions open what is the organization's, what keeps the organization from
//! locking itself out, and that nothing of it is reached around the wall.

mod open_to_any_session;

use fvoci_model::{
    Container, ContainerVisibility, IssuedCalendarFeed, OidcProvider, UserWorkspace, new_id,
};
use fvoci_server::auth::secret::token_digest;
use fvoci_store::Identity;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, PASSWORD, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TestServer, USER1_USERNAME,
    container_path,
};
use crate::fake_oidc::{CLIENT_ID, CLIENT_SECRET, FakeProvider, Person};
use crate::oidc::{Browser, org_of, server_for, set_provider, with_key_and_private_addresses};
use crate::own_space::workspaces_and_own;

use self::open_to_any_session::OPEN_TO_ANY_SESSION;

/// The subject `user1` has at the fake providers of these tests.
pub(crate) const ADMIN_SUBJECT: &str = "subject-of-user1";

/// Ties what `fake` vouches for under `subject` to the account of `client`'s user.
pub(crate) async fn tie(ts: &TestServer, client: &Client, fake: &FakeProvider, subject: &str) {
    let me = client.me().await;
    ts.app
        .store()
        .add_identity(
            &me.id,
            Identity {
                issuer: &fake.issuer,
                subject,
            },
            &me.email,
        )
        .await
        .expect("the identity is tied to the account");
}

/// A session of the person `subject` made through the provider of the organization.
pub(crate) async fn through_provider(
    ts: &TestServer,
    fake: &FakeProvider,
    org_id: &str,
    subject: &str,
) -> Client {
    fake.sign_in_as(Person::new(subject, &format!("{subject}@example.com")));
    let token = Browser::new(ts, fake)
        .sign_in(org_id)
        .await
        .token()
        .to_owned();
    ts.client_with_token(&token)
}

/// `user1`, who administers the organization, in a session made through its provider.
pub(crate) async fn admin_through_provider(
    ts: &TestServer,
    fake: &FakeProvider,
    org_id: &str,
) -> Client {
    tie(ts, &ts.client, fake, ADMIN_SUBJECT).await;
    through_provider(ts, fake, org_id, ADMIN_SUBJECT).await
}

/// Whether an organization takes a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Passwords {
    Taken,
    Refused,
}

/// Sets `ssoRequired` of the organization's provider, the fake one, as `client`.
pub(crate) async fn require_sso(
    client: &Client,
    org_id: &str,
    fake: &FakeProvider,
    passwords: Passwords,
) -> ApiResponse {
    client
        .put(
            &format!("/org/{org_id}/oidc"),
            &json!({
                "issuer": fake.issuer,
                "clientId": CLIENT_ID,
                "ssoRequired": passwords == Passwords::Refused,
            }),
        )
        .await
}

/// Checks the refusal of a change to an organization's provider: 409 with the reason.
#[track_caller]
fn check_refused(response: &ApiResponse, reason: &str) {
    response.check_status(StatusCode::CONFLICT);
    assert_eq!(response.error_reason(), reason, "{}", response.text());
}

/// Checks the refusal of a session that does not open the organization: 401, the
/// problem `sso-required`, and the organization to sign in to.
#[track_caller]
pub(crate) fn check_sso_required(response: &ApiResponse, org_id: &str) {
    assert_eq!(
        response.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        response.text()
    );
    let problem = response.check_problem();
    assert_eq!(problem["type"], "/problems/sso-required", "{problem}");
    assert_eq!(problem["reason"], "sso_required", "{problem}");
    assert_eq!(problem["orgId"], org_id, "{problem}");
}

/// A server whose organization has the fake provider.
struct Scene {
    fake: FakeProvider,
    ts: TestServer,
    org_id: String,
}

impl Scene {
    async fn start() -> Self {
        let fake = FakeProvider::start().await;
        let ts = server_for(&fake).await;
        Self::with_provider(fake, ts).await
    }

    /// The scene of a server set up as `setup`, which trusts the provider.
    async fn on(setup: Setup, fake: FakeProvider) -> Self {
        let setup = setup
            .trusting_oidc_provider(&fake.certificate_der)
            .configure(with_key_and_private_addresses);
        let ts = setup.start().await.init_basic().await;
        Self::with_provider(fake, ts).await
    }

    async fn with_provider(fake: FakeProvider, ts: TestServer) -> Self {
        let org_id = org_of(&ts).await;
        set_provider(&ts, &org_id, &fake).await;
        Self { fake, ts, org_id }
    }

    /// The path of the provider's settings.
    fn provider(&self) -> String {
        format!("/org/{}/oidc", self.org_id)
    }

    /// `user1` in a session made through the provider.
    async fn admin(&self) -> Client {
        admin_through_provider(&self.ts, &self.fake, &self.org_id).await
    }

    /// Sets whether the organization takes a password, as `client`, who may.
    async fn set(&self, client: &Client, passwords: Passwords) -> OidcProvider {
        let set = require_sso(client, &self.org_id, &self.fake, passwords).await;
        set.ok_json()
    }

    /// Has the organization take no password: the session its administrator did it in.
    async fn close(&self) -> Client {
        let admin = self.admin().await;
        let provider = self.set(&admin, Passwords::Refused).await;
        assert!(provider.sso_required, "{provider:?}");
        admin
    }

    /// Checks that the session of `client` does not open the organization.
    async fn check_closed(&self, client: &Client, path: &str) {
        check_sso_required(&client.get(path).await, &self.org_id);
    }

    async fn end(self) {
        self.ts.teardown().await;
        self.fake.stop();
    }
}

/// The boards of the root workspace.
fn boards() -> String {
    format!("{ROOT_WS}/boards")
}

/// The workspaces of the client's user, their own space too, each with whether it asks
/// for its provider.
async fn listed(client: &Client) -> Vec<UserWorkspace> {
    client.get("/users/me/workspaces").await.ok_json()
}

/// From the request after it is switched on, a session made with a password opens
/// nothing of the organization, under a workspace or under the organization, and goes
/// on as the account's own; the session made through the provider
/// opens everything. Switched off, the same password session opens it again: no session
/// was ended.
#[tokio::test]
async fn an_organization_that_takes_no_password_opens_for_its_providers_sessions_only() {
    let scene = Scene::start().await;
    let (ts, org_id) = (&scene.ts, &scene.org_id);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let (boards, provider, by_id) = (boards(), scene.provider(), container_path(&board));
    ts.client.get(&boards).await.check_ok();
    let before = listed(&ts.client).await;
    assert!(before.iter().all(|one| !one.sso_required), "{before:?}");

    let admin = scene.close().await;

    // The sessions that were there, and a password login made now.
    let fresh = ts.login(USER1_USERNAME, PASSWORD).await;
    for client in [&ts.client, &ts.client2, &fresh] {
        for path in [&boards, &by_id] {
            scene.check_closed(client, path).await;
        }
        client.get("/users/me").await.check_ok();
        client.get("/users/me/settings").await.check_ok();
        let orgs: Vec<Value> = client.get("/users/me/organizations").await.ok_json();
        assert!(orgs.iter().any(|org| org["id"] == *org_id), "{orgs:?}");
        // The user's own space, which no organization closes, is checked to ask
        // for no provider where it is listed.
        let (listed, _own) = workspaces_and_own(client).await;
        assert!(!listed.is_empty(), "the workspaces are listed all the same");
        let walled = |one: &UserWorkspace| one.sso_required && one.org_id == *org_id;
        assert!(listed.iter().all(walled), "{listed:?}");
    }
    scene.check_closed(&ts.client, &provider).await;
    // Who does not administer the organization is told what they were told before.
    ts.client2.get(&provider).await.check_not_found();
    let patch = json!({ "title": "not through the wall" });
    check_sso_required(&ts.client.patch(&by_id, &patch).await, org_id);

    for path in [&boards, &provider, &by_id] {
        admin.get(path).await.check_ok();
    }
    let of_admin = listed(&admin).await;
    assert!(of_admin.iter().all(|one| !one.sso_required), "{of_admin:?}");
    let unchanged: Container = admin.get(&by_id).await.ok_json();
    assert_eq!(unchanged.title, board.title);

    assert!(!scene.set(&admin, Passwords::Taken).await.sso_required);
    for client in [&ts.client, &ts.client2, &fresh] {
        client.get(&boards).await.check_ok();
        client.get(&by_id).await.check_ok();
    }
    scene.end().await;
}

/// The page of a link says, before it asks for a password that would be refused, that
/// the organization the link leads into takes sessions made through its provider only,
/// and which organization to sign in to: for a link for members and one for a guest,
/// whoever holds it. It tells no more than the 401 of accepting does, and a token that
/// lets nobody in is answered as before.
#[tokio::test]
async fn a_link_says_that_its_organization_takes_no_password_and_which_it_is() {
    let scene = Scene::start().await;
    let (ts, org_id) = (&scene.ts, &scene.org_id);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let mut tokens = Vec::new();
    for request in [
        json!({"role": "member"}),
        json!({"role": "guest", "containerId": board.id}),
    ] {
        let link = ts
            .client
            .post(&format!("{ROOT_WS}/invitations"), &request)
            .await;
        let link: fvoci_model::Invitation = link.created_json();
        tokens.push(link.token.expect("the token of a new link"));
    }
    let preview = async |client: &Client, token: &str| {
        let body = json!({"token": token});
        client.post("/invitations/preview", &body).await
    };
    let anonymous = ts.anonymous();
    let check = async |client: &Client, required: bool| {
        for token in &tokens {
            let shown: Value = preview(client, token).await.ok_json();
            assert_eq!(shown["ssoRequired"], json!(required), "{shown}");
            // Required, the organization to sign in to is named.
            let named = if required { json!(org_id) } else { Value::Null };
            assert_eq!(shown["organizationId"], named, "{shown}");
        }
    };

    check(&anonymous, false).await;
    let admin = scene.close().await;
    for client in [&anonymous, &ts.client, &ts.client2] {
        check(client, true).await;
    }
    let unknown = preview(&anonymous, "no-such-link").await;
    unknown.check_not_found();
    assert!(!unknown.text().contains(org_id), "{}", unknown.text());

    scene.set(&admin, Passwords::Taken).await;
    check(&anonymous, false).await;
    scene.end().await;
}

/// Taking no password is switched on from a session made through the very provider,
/// and while it is on the provider is not switched off, removed, or set to another
/// issuer or client.
#[tokio::test]
async fn an_organization_does_not_lock_itself_out() {
    let fake = FakeProvider::start().await;
    let other = FakeProvider::start().await;
    let ts = Setup::native()
        .trusting_oidc_provider(&fake.certificate_der)
        .trusting_oidc_provider(&other.certificate_der)
        .configure(with_key_and_private_addresses)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let path = format!("/org/{org_id}/oidc");
    let settings = |provider: &FakeProvider, more: Value| {
        let mut settings = more;
        settings["issuer"] = json!(provider.issuer);
        settings["clientId"] = json!(CLIENT_ID);
        settings["clientSecret"] = json!(CLIENT_SECRET);
        settings
    };

    // No provider yet, and a password: nobody has signed in through it.
    let required = json!({ "ssoRequired": true });
    let early = settings(&fake, required.clone());
    check_refused(&ts.client.put(&path, &early).await, "sso_unproven");
    ts.client.get(&path).await.check_not_found();
    let scene = Scene::with_provider(fake, ts).await;
    let (ts, fake) = (&scene.ts, &scene.fake);
    let by_password = require_sso(&ts.client, &org_id, fake, Passwords::Refused).await;
    check_refused(&by_password, "sso_unproven");

    let admin = scene.admin().await;
    // Another issuer is another provider, which the session was not made through; and
    // one that is switched off lets nobody in.
    for unproven in [
        settings(&other, required),
        settings(fake, json!({ "ssoRequired": true, "enabled": false })),
    ] {
        check_refused(&admin.put(&path, &unproven).await, "sso_unproven");
    }
    let read: OidcProvider = admin.get(&path).await.ok_json();
    assert!(!read.sso_required && read.enabled && read.issuer == fake.issuer);

    scene.set(&admin, Passwords::Refused).await;
    // Each refusal names what of the request would let nobody in.
    for held in [
        settings(fake, json!({ "enabled": false })),
        settings(&other, json!({ "ssoRequired": true, "enabled": false })),
    ] {
        let response = admin.put(&path, &held).await;
        check_refused(&response, "sso_enforced");
        assert_eq!(response.refused_at(), "/enabled", "{held}");
    }
    // Another issuer or client is set aside instead (sso_pending.rs).
    check_refused(&admin.delete(&path).await, "sso_enforced");
    let read: OidcProvider = admin.get(&path).await.ok_json();
    assert!(read.sso_required && read.enabled && read.issuer == fake.issuer);
    assert_eq!(read.client_id, CLIENT_ID);

    // What lets people in as before is changed as ever, and the session still opens.
    let put =
        async |settings: Value| -> OidcProvider { admin.put(&path, &settings).await.ok_json() };
    let changed = put(settings(fake, json!({ "autoJoin": false }))).await;
    assert!(changed.sso_required && !changed.auto_join);
    admin.get(&path).await.check_ok();

    // Switched off also while the provider does not answer: the issuer that stays is
    // not read again, so who is in need not wait for it to get everybody back in.
    fake.redirect_discovery();
    let released = json!({ "ssoRequired": false });
    assert!(!put(settings(fake, released.clone())).await.sso_required);
    ts.client.get(&path).await.check_ok();
    scene.set(&admin, Passwords::Refused).await;

    // Switched off with the change, the provider is another's to become.
    let replaced = put(settings(&other, released)).await;
    assert!(!replaced.sso_required && replaced.issuer == other.issuer);
    // The session made through the issuer before ends with it, also the one that
    // replaced it.
    admin.get(&path).await.check_unauthorized();
    ts.client.delete(&path).await.check_no_content();
    scene.end().await;
    other.stop();
}

/// When the provider is replaced by one of another issuer, the sessions made through
/// the one before end: they open nothing, the organization's notice included, and
/// prove nothing of the new provider. The new provider's session goes on.
#[tokio::test]
async fn a_change_of_issuer_ends_the_sessions_of_the_provider_before() {
    let now = FakeProvider::start().await;
    let before = FakeProvider::start().await;
    let setup = Setup::native().trusting_oidc_provider(&now.certificate_der);
    let scene = Scene::on(setup, before).await;
    let (ts, org_id) = (&scene.ts, &scene.org_id);
    let old = scene.close().await;
    old.get(&boards()).await.check_ok();
    scene.set(&old, Passwords::Taken).await;
    let digest = token_digest(&old.token);
    let origin = ts.app.store().get_session(&digest, 0, 0).await;
    let origin = origin.expect("stored").login;
    let origin = origin.expect("made through the provider");
    assert_eq!(origin.issuer, scene.fake.issuer);
    assert_eq!(&origin.org_id, org_id);

    set_provider(ts, org_id, &now).await;
    let ended = ts.app.store().get_session(&digest, 0, 0).await;
    assert!(ended.is_err(), "the session of the issuer before is ended");
    old.get(&boards()).await.check_unauthorized();
    let ended = require_sso(&old, org_id, &now, Passwords::Refused).await;
    ended.check_unauthorized();
    let new = admin_through_provider(ts, &now, org_id).await;
    let required = require_sso(&new, org_id, &now, Passwords::Refused).await;
    required.check_ok();
    new.get(&boards()).await.check_ok();
    scene.end().await;
    now.stop();
}

/// Who runs the server releases an organization on the administration socket, and
/// nowhere else: the way back in when nobody gets in through the provider.
#[cfg(unix)]
#[tokio::test]
async fn the_administration_socket_releases_an_organization() {
    use crate::admin::socket::{socket_path, socket_request};

    let socket = socket_path();
    let setup = Setup::native().admin_socket(&socket);
    let scene = Scene::on(setup, FakeProvider::start().await).await;
    let (ts, org_id) = (&scene.ts, &scene.org_id);
    let admin = scene.close().await;
    scene.check_closed(&ts.client, &boards()).await;
    let release = async |org_id: &str| {
        let path = format!("/api/v1/admin/orgs/{org_id}/sso/release");
        socket_request(&socket, "POST", &path, "").await
    };

    // Over TCP there is no such route, for nobody: with a session, with the session of
    // the provider, without one.
    let over_tcp = format!("/admin/orgs/{org_id}/sso/release");
    for client in [&ts.client, &admin, &ts.anonymous()] {
        let response = client.post_empty(&over_tcp).await;
        response.check_error(StatusCode::NOT_FOUND, "route not found");
    }
    scene.check_closed(&ts.client, &boards()).await;

    release(org_id).await.check_no_content();
    ts.client.get(&boards()).await.check_ok();
    let provider: OidcProvider = ts.client.get(&scene.provider()).await.ok_json();
    assert!(!provider.sso_required, "released");
    let as_it_was = provider.enabled && provider.issuer == scene.fake.issuer;
    assert!(as_it_was, "and otherwise as it was: {provider:?}");
    // Released already, it stays so; and what names no organization is not there.
    release(org_id).await.check_no_content();
    let records = ts.client.get(&format!("/org/{org_id}/audit")).await;
    let mut records: Vec<Value> = records.ok_json();
    records.retain(|record| record["actor"]["kind"] == "server_operator");
    assert_eq!(records.len(), 1, "only the release that did something");
    // The operator, with nothing of a person.
    assert_eq!(records[0]["actor"], json!({ "kind": "server_operator" }));
    assert_eq!(records[0]["action"], "sso_released");
    for missing in [&new_id(), "no-identifier"] {
        let answer = release(missing).await;
        answer.check_error(404, "not-found", "organization not found");
    }
    scene.end().await;
}

/// What the sweep names in the paths, and a file of the board.
struct Named {
    org_id: String,
    board: Container,
    card_id: String,
    course_id: String,
    unit_id: String,
    unit_comment_id: String,
    meeting_id: String,
    exam_id: String,
    review_id: String,
    note_id: String,
    file_id: String,
    upload_id: String,
    user_id: String,
    category_id: String,
    /// The token of a link for members into the organization's root workspace.
    invitation: String,
}

impl Named {
    fn path(&self, template: &str) -> String {
        // The board is there for what the organization has no trip of, too.
        let board = "containerId boardId tripId travelerId stopId itemId bookingId expenseId \
                     taskId contactId";
        let named: [(&str, &str); 17] = [
            ("workspaceId", ROOT_WORKSPACE_ID),
            ("orgId", &self.org_id),
            (board, &self.board.id),
            ("cardId blockId targetId", &self.card_id),
            ("courseId", &self.course_id),
            ("unitId", &self.unit_id),
            ("meetingId", &self.meeting_id),
            ("examId", &self.exam_id),
            ("commentId", &self.unit_comment_id),
            ("reviewId", &self.review_id),
            ("noteId", &self.note_id),
            ("dayDate", "2026-07-10"),
            ("version fromVersion toVersion partNumber", "1"),
            ("fileId", &self.file_id),
            ("uploadId", &self.upload_id),
            ("userId", &self.user_id),
            ("categoryId", &self.category_id),
        ];
        let mut path = template.trim_start_matches("/api/v1").to_owned();
        for (parameters, value) in named {
            for parameter in parameters.split_whitespace() {
                path = path.replace(&format!("{{{parameter}}}"), value);
            }
        }
        path
    }

    /// Body read before asking whose the request is, where applicable.
    fn body(&self, operation: &str) -> Value {
        let (here, card) = (ROOT_WORKSPACE_ID, &self.card_id);
        match operation {
            "getWorkspaceUsersById" => json!([self.user_id]),
            "reorderCardProperties" => json!([]),
            "reorderFavorites" => json!([card]),
            "importArchive" | "inspectMigration" | "commitMigration" => {
                json!({ "uploadId": self.upload_id })
            }
            "acceptInvitation" | "previewInvitation" => json!({ "token": self.invitation }),
            "createDavToken" => json!({ "name": "device", "orgId": self.org_id }),
            "startTimeEntry" => json!({"workspaceId": here, "blockId": card, "kind": "work"}),
            "createTimeEntry" => json!({
                "workspaceId": here, "blockId": card, "kind": "work",
                "startedAt": 1_000, "endedAt": 2_000,
            }),
            _ => json!({}),
        }
    }
}

/// Makes something with a POST, and answers with it.
async fn made(client: &Client, path: &str, body: Value) -> Value {
    client.post(path, &body).await.created_json()
}

/// The identifier of something that was made.
fn id_of(made: &Value) -> String {
    made["id"].as_str().expect("an identifier").to_owned()
}

/// Makes what the sweep names, as `user1` before the organization takes no password: a
/// board with a card, a file and an open upload, and an open course with a unit (holding
/// one body version), a comment, a study meeting, an exam, a review, and a note.
async fn named(ts: &TestServer, org_id: &str) -> Named {
    let client = &ts.client;
    let make = async |path: String, body: Value| id_of(&made(client, &path, body).await);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let cards = format!("{ROOT_WS}/boards/{}/cards", board.id);
    let card_id = make(cards, json!({ "title": "A card of the organization" })).await;

    let course = json!({ "title": "A course of the organization", "visibility": "open" });
    let course_id = make(format!("{ROOT_WS}/courses"), course).await;
    let course = format!("{ROOT_WS}/courses/{course_id}");
    let unit = json!({ "title": "A unit of the organization" });
    let unit = made(client, &format!("{course}/units"), unit).await;
    let unit_id = id_of(&unit);
    let at_unit = format!("{course}/units/{unit_id}");
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "unit content"}]}]});
    let written = json!({"readAt": unit["updatedAt"], "body": body});
    client.patch(&at_unit, &written).await.check_ok();
    let meeting = json!({ "title": "A meeting", "startsAt": 1_800_000_000_000_i64 });
    let exam = json!({ "title": "An exam", "maxScore": 100.0 });
    let note = json!({"kind": "question", "content": "sso test note"});

    let file = reqwest::multipart::Part::bytes(b"of the organization".to_vec()).file_name("a.txt");
    let files = format!("{}/files", container_path(&board));
    let request = client.request(Method::POST, &files);
    let request = request.multipart(reqwest::multipart::Form::new().part("file", file));
    let uploaded = Client::send(request).await.value();
    let upload =
        crate::uploads::tus_create_file(client, ROOT_WORKSPACE_ID, &board.id, "later.bin", 1).await;
    upload.check_created();
    // The category every user has, made when the sidebar is first read.
    let categories = crate::sidebar::category_boards(client, ROOT_WORKSPACE_ID).await;
    Named {
        org_id: org_id.to_owned(),
        board,
        card_id,
        unit_comment_id: make(format!("{at_unit}/comments"), json!({ "body": body })).await,
        meeting_id: make(format!("{course}/meetings"), meeting).await,
        exam_id: make(format!("{course}/exams"), exam).await,
        review_id: make(format!("{at_unit}/reviews"), json!({"intervalDays": 3})).await,
        note_id: make(format!("{at_unit}/notes"), note).await,
        course_id,
        unit_id,
        file_id: uploaded["fileId"].as_str().expect("a file").to_owned(),
        upload_id: upload.header("fvoci-upload-id"),
        user_id: ts.client2.me().await.id,
        category_id: categories[0].category.id.clone(),
        invitation: ts.member_link().await,
    }
}

/// Every operation of the contract, by its method, its path as written there, and its
/// identifier.
fn operations() -> Vec<(String, String, String)> {
    let contract: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/openapi.json"
    )))
    .expect("the contract is JSON");
    let mut operations = Vec::new();
    for (template, methods) in contract["paths"].as_object().expect("paths") {
        for (method, operation) in methods.as_object().expect("operations") {
            if let Some(id) = operation["operationId"].as_str() {
                operations.push((method.to_uppercase(), template.clone(), id.to_owned()));
            }
        }
    }
    operations
}

/// What one operation of the sweep was answered.
struct Answer {
    status: StatusCode,
    reason: String,
    org_id: String,
    /// The operation and its answer, to be told.
    told: String,
}

impl Answer {
    fn says_sso_required_of(&self, org_id: &str) -> bool {
        self.status == StatusCode::UNAUTHORIZED
            && self.reason == "sso_required"
            && self.org_id == org_id
    }
}

/// Asks every operation of the contract that is not the account's own, as `client`.
async fn sweep(client: &Client, named: &Named) -> Vec<Answer> {
    let mut answers = Vec::new();
    for (method, template, operation) in operations() {
        if OPEN_TO_ANY_SESSION.contains(&operation.as_str()) {
            continue;
        }
        let req = client
            .request(method.parse().expect("a method"), &named.path(&template))
            .json(&named.body(&operation));
        let response = Client::send(req).await;
        let body: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        let read = |key, hdr| {
            let value = if method == "HEAD" {
                response.headers.get(hdr).and_then(|v| v.to_str().ok())
            } else {
                body[key].as_str()
            };
            value.unwrap_or_default().to_owned()
        };
        let (reason, org_id) = (
            read("reason", "fvoci-problem-reason"),
            read("orgId", "fvoci-problem-org-id"),
        );
        answers.push(Answer {
            status: response.status,
            told: format!(
                "{operation} ({method} {template}): {} {body}",
                response.status
            ),
            reason,
            org_id,
        });
    }
    answers
}

/// A server whose organization takes no password, with what the sweep names, made
/// before, and the session of its administrator made through the provider.
async fn walled() -> (Scene, Named, Client) {
    let scene = Scene::on(Setup::local_mode(), FakeProvider::start().await).await;
    let named = named(&scene.ts, &scene.org_id).await;
    let admin = scene.close().await;
    (scene, named, admin)
}

/// Nothing of an organization that takes no password is reached around the wall: with
/// a password session of its administrator, every operation of the contract that is
/// not the account's own answers that the session does not open the organization,
/// whether it names a workspace, the organization, or neither. An operation that is
/// added is asked too.
#[tokio::test]
async fn nothing_of_the_organization_is_reached_around_the_wall() {
    let (scene, named, admin) = walled().await;
    let told = |answers: Vec<Answer>, wrong: &dyn Fn(&Answer) -> bool| -> Vec<String> {
        let wrong = answers.into_iter().filter(|answer| wrong(answer));
        wrong.map(|answer| answer.told).collect()
    };

    let answers = sweep(&scene.ts.client, &named).await;
    let read = answers.len();
    assert!(read > 60, "the contract was read: {read} operations");
    let violations = told(answers, &|one| !one.says_sso_required_of(&named.org_id));
    assert!(
        violations.is_empty(),
        "reached with a session that does not open the organization:\n{}",
        violations.join("\n")
    );
    // Nothing was changed on the way.
    let board: Container = admin.get(&container_path(&named.board)).await.ok_json();
    assert_eq!(board.title, named.board.title);
    let cards = format!("{ROOT_WS}/boards/{}/cards", named.board.id);
    let cards: Vec<Value> = admin.get(&cards).await.ok_json();
    assert_eq!(cards.len(), 1, "{cards:?}");

    // It was the wall that answered, not what the requests lack: the session the
    // organization takes is told of none of them that it is not signed in.
    let answers = sweep(&admin, &named).await;
    let stopped = told(answers, &|one| one.status == StatusCode::UNAUTHORIZED);
    assert!(
        stopped.is_empty(),
        "refused the session made through the provider:\n{}",
        stopped.join("\n")
    );
    assert_calendar_feed_excludes_walled_org(&scene.ts, &admin, &named).await;
    scene.end().await;
}

/// Minting a personal `.ics` feed with a password session and fetching it unauthenticated
/// never exports a due card, course meeting, dated exam, or unit review from an
/// organization behind the SSO wall.
async fn assert_calendar_feed_excludes_walled_org(ts: &TestServer, admin: &Client, named: &Named) {
    let me = admin.me().await;
    let today = fvoci_model::utc_date(fvoci_server::auth::now_millis()).expect("today");
    let due_day = fvoci_model::add_days(&today, 3).expect("due_day");
    let board = json!({
        "visibility": "open", "title": "Walled Due Board", "dueDatePropertyId": "due",
        "cardProperties": [
            {"id": "assignee", "name": "Assignee", "type": "person", "options": []},
            {"id": "due", "name": "Due", "type": "date", "options": []}
        ]
    });
    let board = id_of(&made(admin, &boards(), board).await);
    let card = json!({
        "title": "Walled Secret Due Card",
        "properties": {"assignee": me.id, "due": {"from": due_day}}
    });
    made(admin, &format!("{ROOT_WS}/boards/{board}/cards"), card).await;
    let exam = json!({"title": "Walled Secret Exam", "examDate": due_day, "maxScore": 100.0});
    let exams = format!("{ROOT_WS}/courses/{}/exams", named.course_id);
    made(admin, &exams, exam).await;

    let feed = "/users/me/calendar-feed";
    let issued = ts.client.post(feed, &json!({})).await;
    let url = issued.created_json::<IssuedCalendarFeed>().https_url;
    let path = url.find("/api/v1/calendar/").expect("calendar path");
    let resp = reqwest::get(format!("{}{}", ts.base_url, &url[path..])).await;
    let resp = resp.expect("fetch .ics");
    assert_eq!(resp.status(), StatusCode::OK, "feed responds 200");
    let ics = resp.text().await.expect("ics body");
    for forbidden in [
        "BEGIN:VEVENT",
        "Walled Secret Due Card",
        "A meeting",
        "Walled Secret Exam",
        "A unit of the organization",
    ] {
        assert!(!ics.contains(forbidden), "{forbidden:?} leaked:\n{ics}");
    }
    ts.client.delete(feed).await.check_no_content();
}

/// An import looks at no upload for a session that does not open the workspace's
/// organization: it is told so before the body is read, whatever upload it names, and
/// the upload stays. A workspace that is not there is not there, as for anybody.
#[tokio::test]
async fn an_import_looks_at_no_upload_for_a_session_that_opens_nothing() {
    let scene = Scene::start().await;
    let client = &scene.ts.client;
    let upload =
        crate::uploads::tus_create_import(client, ROOT_WORKSPACE_ID, "archive.zip", 1).await;
    upload.check_created();
    let upload_id = upload.header("fvoci-upload-id");
    let admin = scene.close().await;

    let import = async |workspace: &str, upload: &str| {
        let import = format!("/w/{workspace}/archive/import");
        client.post(&import, &json!({ "uploadId": upload })).await
    };
    for upload in [&upload_id, &new_id()] {
        check_sso_required(&import(ROOT_WORKSPACE_ID, upload).await, &scene.org_id);
    }
    import(&new_id(), &upload_id).await.check_not_found();
    // The upload is there as it was: its owner finds it open.
    let open = crate::uploads::tus_head(&admin, ROOT_WORKSPACE_ID, &upload_id).await;
    open.check_ok();
    scene.end().await;
}

/// The public link of a board, and of a course, stays open when its organization takes no
/// password: it asks for no session, and reads the same for a session that does not open
/// the organization, for the one that does, and for nobody. The same by the workspace is
/// closed to the session that does not open the organization.
#[tokio::test]
async fn a_public_link_stays_open_and_reads_the_same_for_a_session_that_opens_nothing() {
    let (scene, named, admin) = walled().await;
    let (ts, anonymous) = (&scene.ts, scene.ts.anonymous());
    let (board, course) = (&named.board.id, &named.course_id);
    let (board_token, course_token) = (ts.share(board).await, ts.share(course).await);
    let info = format!("/files/{}/info", named.file_id);
    let unit = format!("/units/{}", named.unit_id);
    // Under the workspace and under the link, whose views are the blocks of type view
    // (a link reads its blocks a shape at a time).
    for (token, under, id, rest, shared_rest) in [
        (&board_token, "containers", board, "", "?"),
        (
            &board_token,
            "boards",
            board,
            "/views",
            "/blocks?type=view&",
        ),
        (&board_token, "boards", board, "/cards", "/cards?"),
        (
            &board_token,
            "containers",
            board,
            &info,
            &format!("{info}?"),
        ),
        (&course_token, "containers", course, "", "?"),
        (&course_token, "courses", course, "/units", "/units?"),
        (&course_token, "courses", course, &unit, &format!("{unit}?")),
    ] {
        let shared = format!("/shared/{id}{shared_rest}readToken={token}");
        let as_anybody = anonymous.get(&shared).await;
        as_anybody.check_ok();
        for signed_in in [&ts.client, &admin] {
            let response = signed_in.get(&shared).await;
            response.check_ok();
            assert_eq!(response.value(), as_anybody.value(), "{shared}");
        }
        // A wrong token is told what anybody's is.
        let wrong = format!("/shared/{id}{shared_rest}readToken=not-the-token");
        let as_anybody = anonymous.get(&wrong).await;
        assert!(as_anybody.status.is_client_error(), "{wrong}");
        let signed_in = ts.client.get(&wrong).await;
        assert_eq!(signed_in.status, as_anybody.status, "{wrong}");
        let by_workspace = format!("{ROOT_WS}/{under}/{id}{rest}");
        scene.check_closed(&ts.client, &by_workspace).await;
        admin.get(&by_workspace).await.check_ok();
    }
    scene.end().await;
}

/// The two organizations of [`two_organizations`], and `user1` in both.
pub(crate) struct Two {
    pub(crate) ts: TestServer,
    pub(crate) ours: String,
    pub(crate) theirs: String,
    pub(crate) their_workspace: String,
}

/// A server with a second organization, which `user1` administers too, both with the
/// fake provider as theirs.
pub(crate) async fn two_organizations(fake: &FakeProvider) -> Two {
    use fvoci_model::{OrgRole, Workspace, WorkspaceRole};
    use fvoci_server::app::secret_context;
    use fvoci_store::StoredProvider;

    let ts = server_for(fake).await;
    let ours = org_of(&ts).await;
    set_provider(&ts, &ours, fake).await;
    let their_workspace = new_id();
    let theirs = ts
        .app
        .store()
        .create_organization(
            "theirs",
            &Workspace {
                id: their_workspace.clone(),
                ..Workspace::default()
            },
        )
        .await
        .expect("a second organization");
    let their_store = ts.app.store().for_org(&theirs).expect("an identifier");
    let user1 = ts.client.me().await.id;
    their_store
        .add_organization_member(&user1, OrgRole::Admin)
        .await
        .expect("user1 administers theirs");
    their_store
        .add_workspace_member(&their_workspace, &user1, WorkspaceRole::Admin)
        .await
        .expect("user1 is in their workspace");
    their_store
        .put_oidc_provider(&StoredProvider {
            id: String::new(),
            org_id: theirs.clone(),
            issuer: fake.issuer.clone(),
            client_id: CLIENT_ID.to_owned(),
            sealed_client_secret: crate::oidc::secret_key().seal(
                CLIENT_SECRET,
                &secret_context(&theirs, &fake.issuer, CLIENT_ID),
            ),
            auto_join: true,
            enabled: true,
            created_at: 0,
            updated_at: 0,
            sso_required: false,
            revision: 0,
        })
        .await
        .expect("their provider");
    Two {
        ts,
        ours,
        theirs,
        their_workspace,
    }
}

/// A password opens the organization that takes one while another takes none; the
/// session of one organization's provider does not open another that takes none, also
/// where the two providers are one issuer; and who has no place in an organization is
/// told nothing of its taking no password.
#[tokio::test]
async fn one_organizations_wall_is_not_anothers() {
    let fake = FakeProvider::start().await;
    let two = two_organizations(&fake).await;
    let (ts, ours, theirs) = (&two.ts, &two.ours, &two.theirs);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let (our_boards, by_id) = (boards(), container_path(&board));
    let their_boards = format!("/w/{}/boards", two.their_workspace);
    tie(ts, &ts.client, &fake, ADMIN_SUBJECT).await;
    let through_ours = through_provider(ts, &fake, ours, ADMIN_SUBJECT).await;
    let through_theirs = through_provider(ts, &fake, theirs, ADMIN_SUBJECT).await;
    assert_eq!(through_ours.me().await.id, through_theirs.me().await.id);
    let required = require_sso(&through_ours, ours, &fake, Passwords::Refused).await;
    required.check_ok();

    // Ours takes no password; theirs does. The session of their provider is no session
    // of ours.
    let our_provider = format!("/org/{ours}/oidc");
    for client in [&ts.client, &through_theirs] {
        for path in [&our_boards, &by_id, &our_provider] {
            check_sso_required(&client.get(path).await, ours);
        }
        client.get(&their_boards).await.check_ok();
    }
    let their_provider = format!("/org/{theirs}/oidc");
    ts.client.get(&their_provider).await.check_ok();
    let listed = listed(&ts.client).await;
    for one in &listed {
        assert_eq!(one.sso_required, one.org_id == *ours, "{one:?}");
    }
    assert!(listed.iter().any(|one| one.org_id == *theirs));

    // The session of ours opens ours, and theirs, which takes any.
    for path in [&our_boards, &by_id, &their_boards] {
        through_ours.get(path).await.check_ok();
    }

    // Theirs takes none either, from a session of its own provider.
    let unproven = require_sso(&through_ours, theirs, &fake, Passwords::Refused).await;
    check_refused(&unproven, "sso_unproven");
    let proven = require_sso(&through_theirs, theirs, &fake, Passwords::Refused).await;
    proven.check_ok();
    for client in [&through_ours, &ts.client] {
        check_sso_required(&client.get(&their_boards).await, theirs);
    }
    through_theirs.get(&their_boards).await.check_ok();
    through_ours.get(&our_boards).await.check_ok();
    two.ts.teardown().await;
    fake.stop();
}

/// Who has no place in an organization that takes no password is told what anybody is
/// told of what is not theirs: that it is not there.
#[tokio::test]
async fn who_has_no_place_in_the_organization_learns_nothing_of_its_wall() {
    let fake = FakeProvider::start().await;
    let two = two_organizations(&fake).await;
    let (ts, ours) = (&two.ts, &two.ours);
    let board = ts
        .create_board(ROOT_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    // Somebody of theirs alone: their provider let them in, and into nothing of ours.
    let outsider = through_provider(ts, &fake, &two.theirs, "subject-of-an-outsider").await;
    let admin = admin_through_provider(ts, &fake, ours).await;
    let paths = [
        boards(),
        format!("/org/{ours}/oidc"),
        container_path(&board),
    ];
    let told = async || {
        let mut told = Vec::new();
        for path in &paths {
            let response = outsider.get(path).await;
            response.check_not_found();
            told.push(response.error_message());
        }
        told
    };
    let before = told().await;
    let required = require_sso(&admin, ours, &fake, Passwords::Refused).await;
    required.check_ok();
    assert_eq!(told().await, before, "the same answers as before");
    let (listed, _own) = workspaces_and_own(&outsider).await;
    let listed = listed.iter().map(|one| (&one.id, one.sso_required));
    let listed: Vec<_> = listed.collect();
    assert_eq!(listed, [(&two.their_workspace, false)]);
    two.ts.teardown().await;
    fake.stop();
}

/// Who holds the link of an invitation into an organization that takes no password and
/// is signed in with a password, though no member of it, is told so by the
/// organization the link names, and let in nowhere: the link opens it to a session of
/// its provider.
#[tokio::test]
async fn a_link_into_an_organization_that_takes_no_password_lets_no_password_in() {
    let fake = FakeProvider::start().await;
    let two = two_organizations(&fake).await;
    let (ts, ours) = (&two.ts, &two.ours);
    // Somebody of theirs alone, who signs in with a password.
    let mut outsider = fvoci_model::User {
        id: new_id(),
        username: "theirs-only".to_owned(),
        email: "theirs-only@sample.com".to_owned(),
        password_hash: fvoci_server::auth::password::hash_password(PASSWORD).expect("a hash"),
        ..fvoci_model::User::default()
    };
    let their_store = ts.app.store().for_org(&two.theirs).expect("an identifier");
    let stored = their_store.create_user(&mut outsider).await;
    stored.expect("an account of theirs");
    let outsider = ts.login("theirs-only", PASSWORD).await;
    let link = ts.member_link().await;
    let admin = admin_through_provider(ts, &fake, ours).await;
    let required = require_sso(&admin, ours, &fake, Passwords::Refused).await;
    required.check_ok();

    // How many links of the organization were used.
    let used = async || {
        let our_store = ts.app.store().for_org(ours).expect("an identifier");
        let used = our_store.count_rows("invitations WHERE uses > 0").await;
        used.expect("the links are counted")
    };
    let used_before = used().await;
    let accept = json!({ "token": link });
    let refused = outsider.post("/invitations/accept", &accept).await;
    check_sso_required(&refused, ours);
    let let_into = listed(&outsider).await;
    let nowhere = let_into.iter().all(|one| one.org_id != *ours);
    assert!(nowhere, "let in nowhere: {let_into:?}");
    assert_eq!(used().await, used_before, "nothing of the link was used");
    two.ts.teardown().await;
    fake.stop();
}

/// A guest of a board of an organization that takes no password gets in through its
/// provider as the guest they are, whether the organization lets newcomers in through
/// it or not: their board opens, and they join nothing else.
#[tokio::test]
async fn a_guest_signs_in_through_the_provider_as_a_guest() {
    for auto_join in [false, true] {
        let scene = Scene::start().await;
        let (ts, org_id) = (&scene.ts, &scene.org_id);
        let board = json!({"visibility": "private", "title": "For a guest"});
        let board = id_of(&made(&ts.client, &boards(), board).await);
        let guests = format!("{ROOT_WS}/guest-invitations");
        let guests = ts.client.put(&guests, &json!({"enabled": true})).await;
        guests.check_ok();
        let link = json!({"role": "guest", "containerId": board});
        let link = made(&ts.client, &format!("{ROOT_WS}/invitations"), link).await;
        let accept = json!({"token": link["token"], "account": {
            "username": "guest", "email": "guest@example.com", "password": PASSWORD,
        }});
        let accepted = ts.anonymous().post("/invitations/accept", &accept).await;
        accepted.check_ok();
        let guest = ts.login("guest", PASSWORD).await;
        let guest_id = guest.me().await.id;
        tie(ts, &guest, &scene.fake, "guest").await;
        let settings = json!({
            "issuer": scene.fake.issuer, "clientId": CLIENT_ID,
            "autoJoin": auto_join, "ssoRequired": true,
        });
        let admin = scene.admin().await;
        admin.put(&scene.provider(), &settings).await.check_ok();
        let on_the_board = format!("{ROOT_WS}/containers/{board}");
        scene.check_closed(&guest, &on_the_board).await;

        let through = through_provider(ts, &scene.fake, org_id, "guest").await;
        assert_eq!(through.me().await.id, guest_id, "autoJoin {auto_join}");
        through.get(&on_the_board).await.check_ok();
        let (workspaces, _own) = workspaces_and_own(&through).await;
        let workspaces = workspaces.iter().map(|one| (one.id.as_str(), one.role));
        // A guest still, of that workspace alone, and no member of the organization.
        let expected = [(ROOT_WORKSPACE_ID, fvoci_model::WorkspaceRole::Guest)];
        let workspaces: Vec<_> = workspaces.collect();
        assert_eq!(workspaces, expected, "autoJoin {auto_join}");
        let member = ts.app.store().is_organization_member(&guest_id).await;
        assert!(!member.expect("the membership"), "autoJoin {auto_join}");
        scene.end().await;
    }
}

/// Time entries obey the SSO wall: a password session is refused with 401 `sso_required`
/// when starting or logging time on a card or course unit of an SSO-required organization
/// (whether `workspaceId` is sent or omitted), and sees nothing of entries recorded there
/// across `active`, `entries`, `stop`, `patch`, and `delete`.
#[tokio::test]
async fn time_entries_obey_the_sso_wall() {
    const START: &str = "/users/me/time/start";
    const ENTRIES: &str = "/users/me/time/entries";
    let (scene, named, admin) = walled().await;
    let (client, here) = (&scene.ts.client, ROOT_WORKSPACE_ID);
    let (card, unit) = (&named.card_id, &named.unit_id);

    // Password session cannot start or log time on either a card or a unit behind the wall,
    // whether workspaceId is supplied or resolved from blockId.
    for (path, body) in [
        (
            START,
            json!({"workspaceId": here, "blockId": card, "kind": "work"}),
        ),
        (START, json!({"blockId": card, "kind": "work"})),
        (
            START,
            json!({"workspaceId": here, "blockId": unit, "kind": "study"}),
        ),
        (START, json!({"blockId": unit, "kind": "study"})),
        (
            ENTRIES,
            json!({"workspaceId": here, "blockId": card, "kind": "work",
                "startedAt": 1_000, "endedAt": 2_000}),
        ),
        (
            ENTRIES,
            json!({"blockId": unit, "kind": "lecture", "startedAt": 3_000, "endedAt": 4_000}),
        ),
    ] {
        check_sso_required(&client.post(path, &body).await, &named.org_id);
    }

    // Provider session succeeds for both manual log and active timer.
    let manual = json!({"blockId": unit, "kind": "lecture",
        "startedAt": 1_000, "endedAt": 6_000, "note": "sso unit"});
    let manual = id_of(&made(&admin, ENTRIES, manual).await);
    let active = json!({"blockId": card, "kind": "work", "note": "sso active"});
    let active = id_of(&made(&admin, START, active).await["entry"]);

    // Password session sees nothing of the walled organization's entries and cannot
    // stop, edit, or delete them.
    let shown: Value = client.get("/users/me/time/active").await.ok_json();
    assert_eq!(shown["entry"], Value::Null, "hidden active timer");
    let shown: Value = client.get(ENTRIES).await.ok_json();
    assert_eq!(shown["entries"], json!([]), "hidden list");
    assert_eq!(shown["summary"]["totalMs"], 0, "hidden from the summary");
    assert_eq!(shown["summary"]["count"], 0, "hidden from the summary");
    let (manual_at, active_at) = (format!("{ENTRIES}/{manual}"), format!("{ENTRIES}/{active}"));
    let tampered = json!({"note": "tampered"});
    for refused in [
        client.post_empty("/users/me/time/stop").await,
        client.patch(&manual_at, &tampered).await,
        client.delete(&manual_at).await,
        client.delete(&active_at).await,
    ] {
        refused.check_not_found();
    }
    // Starting a personal timer stops the walled active timer without leaking it in `stopped`.
    let own = made(client, START, json!({"kind": "study"})).await;
    assert!(
        own.get("stopped").is_none(),
        "leaks the closed timer: {own}"
    );

    // Provider session sees both its entries intact (active one now stopped) and none of
    // the password-protected personal space entry.
    let shown: Value = admin.get(ENTRIES).await.ok_json();
    assert_eq!(shown["summary"]["count"], 2, "both of the organization's");
    let entries = shown["entries"].as_array().expect("entries").iter();
    let intact = entries.filter(|one| one["id"] == *manual && one["note"] == "sso unit");
    assert_eq!(intact.count(), 1, "the manual entry is intact");
    scene.end().await;
}

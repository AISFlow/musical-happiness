//! Positive parity for every operation published in the HTTP contract.

#[path = "workspace_operations/accounting.rs"]
mod accounting;
#[path = "workspace_operations/actions.rs"]
mod actions;
#[path = "workspace_operations/appearances.rs"]
mod appearances;
#[path = "workspace_operations/boards.rs"]
mod boards;
#[path = "workspace_operations/card_templates.rs"]
mod card_templates;
#[path = "workspace_operations/catalogs.rs"]
mod catalogs;
#[path = "workspace_operations/files.rs"]
mod files;
#[path = "workspace_operations/fsrs.rs"]
mod fsrs;
#[path = "workspace_operations/goals.rs"]
mod goals;
#[path = "workspace_operations/identity.rs"]
mod identity;
#[path = "workspace_operations/inline_comments.rs"]
mod inline_comments;
#[path = "workspace_operations/journals.rs"]
mod journals;
#[path = "workspace_operations/knowledge.rs"]
mod knowledge;
#[path = "workspace_operations/library.rs"]
mod library;
#[path = "workspace_operations/library_sync.rs"]
mod library_sync;
#[path = "workspace_operations/lifecycle.rs"]
mod lifecycle;
#[path = "workspace_operations/mail_events.rs"]
mod mail_events;
#[path = "workspace_operations/reader.rs"]
mod reader;
#[path = "workspace_operations/routines.rs"]
mod routines;
#[path = "workspace_operations/seals.rs"]
mod seals;
#[path = "workspace_operations/service.rs"]
mod service;
#[path = "workspace_operations/shared.rs"]
mod shared;
#[path = "workspace_operations/sites.rs"]
mod sites;
#[path = "workspace_operations/synced_blocks.rs"]
mod synced_blocks;
#[path = "workspace_operations/trash_valve.rs"]
mod trash_valve;
#[path = "workspace_operations/trips.rs"]
mod trips;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use fvoci_model::{OrgKind, User, UserWorkspace, new_id};
use reqwest::{Method, RequestBuilder};
use serde_json::{Value, json};

use super::common::{ApiResponse, Client, PASSWORD, Setup, TestServer};
use super::fake_anthropic::FakeAnthropic;
use super::fake_geo::FakeGeo;
use super::open;
use super::routes::workspace_routes;

type Parameters<'a> = &'a [(&'a str, &'a str)];

struct Case {
    client: Client,
    label: String,
    workspace: String,
    org: String,
    instance_admin: bool,
    user: String,
    peer: String,
    seen: BTreeMap<&'static str, u16>,
    responses: BTreeMap<&'static str, Vec<Value>>,
    identifiers: Vec<String>,
    forbidden: Vec<String>,
}

impl Case {
    async fn founder(
        server: &TestServer,
        smtp: &super::fake_smtp::FakeSmtp,
        name: &str,
        forbidden: Vec<String>,
    ) -> Self {
        let registered = server
            .anonymous()
            .post(
                "/register",
                &json!({
                    "username": name, "email": format!("{name}@example.test"),
                    "password": PASSWORD, "organizationName": name,
                }),
            )
            .await;
        // The server confirms addresses: the registration waits for its mailed link.
        assert_eq!(registered.status.as_u16(), 202, "{}", registered.text());
        let email = format!("{name}@example.test");
        let confirmed = service::confirm(server, smtp, &email, &forbidden, 1).await;
        let logged_in = server
            .anonymous()
            .post("/login", &json!({"email": email, "password": PASSWORD}))
            .await;
        assert_eq!(logged_in.status.as_u16(), 204, "login succeeds");
        let client = Client::new(
            &server.base_url,
            &logged_in.session_cookie().expect("login cookie"),
        );
        let account = client.me().await;
        let user = account.id;
        let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
        let kinds: Vec<OrgKind> = listed.iter().map(|listed| listed.kind).collect();
        assert_eq!(
            kinds,
            [OrgKind::Shared, OrgKind::Personal],
            "a founder sees only the workspace of their organization, and their own space"
        );
        let workspace = listed[0].id.clone();
        let access = server
            .app
            .store()
            .resolve_workspace(&user, &workspace)
            .await
            .expect("workspace directory")
            .expect("founder admission");
        let store = server
            .app
            .store()
            .for_org(&access.org_id)
            .expect("organization scope");
        let mut peer = User {
            id: new_id(),
            username: format!("{name}-peer"),
            email: format!("{name}-peer@example.test"),
            ..User::default()
        };
        store
            .create_user(&mut peer)
            .await
            .expect("another member in this organization");
        let mut case = Self {
            client,
            label: name.to_owned(),
            identifiers: vec![
                name.to_owned(),
                workspace.clone(),
                user.clone(),
                peer.id.clone(),
                access.org_id.clone(),
            ],
            workspace,
            org: access.org_id,
            instance_admin: account.is_admin,
            user,
            peer: peer.id,
            seen: BTreeMap::new(),
            responses: BTreeMap::new(),
            forbidden,
        };
        case.record("register", &registered);
        case.record("completeEmailVerification", &confirmed);
        case.record("login", &logged_in);
        case
    }

    fn request(&self, operation: &str, parameters: Parameters<'_>) -> RequestBuilder {
        let (method, mut path) = if let Some((method, suffix, _)) =
            workspace_routes().find(|(_, _, name)| *name == operation)
        {
            (
                (*method).to_owned(),
                format!("/w/{}{suffix}", self.workspace),
            )
        } else {
            contract()["paths"]
                .as_object()
                .expect("paths")
                .iter()
                .find_map(|(path, methods)| {
                    methods
                        .as_object()
                        .expect("methods")
                        .iter()
                        .find_map(|(method, spec)| {
                            (spec["operationId"] == operation).then(|| {
                                (
                                    method.to_uppercase(),
                                    path.trim_start_matches("/api/v1").to_owned(),
                                )
                            })
                        })
                })
                .unwrap_or_else(|| panic!("unknown operation {operation}"))
        };
        for (key, value) in parameters {
            path = path.replace(&format!("{{{key}}}"), value);
            // A board is a container: its identifier fills the paths of the operations
            // on a board or a wiki as well as those on a board alone.
            if *key == "boardId" {
                path = path.replace("{containerId}", value);
            }
        }
        path = path
            .replace("{orgId}", &self.org)
            .replace("{workspaceId}", &self.workspace);
        assert!(
            !path.contains('{'),
            "unfilled parameter for {operation}: {path}"
        );
        self.client
            .request(method.parse().expect("contract HTTP method"), &path)
    }

    async fn send(&mut self, operation: &'static str, request: RequestBuilder) -> ApiResponse {
        let response = Client::send(request).await;
        assert!(
            response.status.is_success()
                || (operation == "finishOidcLogin" && response.status.as_u16() == 303),
            "{operation} in {}: {} {}",
            self.workspace,
            response.status,
            response.text()
        );
        self.record(operation, &response);
        response
    }

    fn record(&mut self, operation: &'static str, response: &ApiResponse) {
        if let Some(previous) = self.seen.insert(operation, response.status.as_u16()) {
            assert_eq!(
                previous,
                response.status.as_u16(),
                "repeated {operation} has the same outcome"
            );
        }
        self.assert_is_ours(operation, &response.body);
        // Instance authority is intentionally different from organization ownership.
        if operation == "setUserAdmin" || operation.starts_with("operator") {
            return;
        }
        let body = serde_json::from_slice(&response.body).unwrap_or_else(|_| {
            if response.body.starts_with(b"PK") {
                json!("<archive>")
            } else if response.body.starts_with(b"\x89PNG") {
                json!("<png>")
            } else if response.body.starts_with(b"<!DOCTYPE html>") {
                // A seal's receipt: its digests and times are each organization's own.
                json!("<html>")
            } else if response.body.starts_with(b"BEGIN:VCALENDAR\r\n") {
                json!({
                    "calendar": true,
                    "events": response.text().matches("BEGIN:VEVENT\r\n").count(),
                })
            } else if operation == "exportOrgAudit" {
                Value::Array(
                    response
                        .text()
                        .lines()
                        .map(|line| serde_json::from_str(line).expect("NDJSON audit line"))
                        .collect(),
                )
            } else {
                json!(response.text())
            }
        });
        self.responses
            .entry(operation)
            .or_default()
            .push(comparable_response(&body, "", &self.label));
    }

    fn assert_is_ours(&self, operation: &str, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        for value in &self.forbidden {
            assert!(
                !text.contains(value),
                "{operation} leaked first-organization data {value}"
            );
        }
    }

    async fn run(
        &mut self,
        operation: &'static str,
        parameters: Parameters<'_>,
        body: Value,
    ) -> ApiResponse {
        self.send(operation, self.request(operation, parameters).json(&body))
            .await
    }

    async fn present(
        &mut self,
        operation: &'static str,
        parameters: Parameters<'_>,
        expected: &str,
    ) -> ApiResponse {
        let response = self.run(operation, parameters, json!({})).await;
        assert!(
            response.text().contains(expected),
            "{operation} must return the seeded item {expected}: {}",
            response.text()
        );
        response
    }

    fn remember(&mut self, value: &Value, field: &str) -> String {
        let id = value[field]
            .as_str()
            .unwrap_or_else(|| panic!("{field} in {value}"))
            .to_owned();
        self.identifiers.push(id.clone());
        id
    }

    fn assert_complete(&self) {
        let expected: BTreeSet<&str> = contract()["paths"]
            .as_object()
            .expect("paths")
            .iter()
            .flat_map(|(_, methods)| methods.as_object().expect("methods").values())
            .filter_map(|operation| operation["operationId"].as_str())
            .collect();
        assert_eq!(
            self.seen.keys().copied().collect::<BTreeSet<_>>(),
            expected,
            "every published operation needs a case, including instance authority"
        );
    }
}

/// What each operation of the instance's operator answers the first founder, its
/// operator; the later founder is refused every one (403).
const OPERATOR_STATUSES: [(&str, u16); 31] = [
    ("operatorOverview", 200),
    ("operatorUpdatePolicies", 200),
    ("operatorSearchUsers", 200),
    ("operatorGetPersonalDataPackage", 200),
    ("operatorSetUserSuspension", 200),
    ("operatorVerifyUserEmail", 204),
    ("operatorEraseUser", 204),
    ("operatorGetOrgEntitlements", 200),
    ("operatorSetOrgEntitlements", 200),
    ("operatorGetOrgOpencodeApproval", 200),
    ("operatorSetOrgOpencodeApproval", 200),
    ("operatorWithdrawOrgOpencodeApproval", 200),
    ("operatorGetOrgSecretModules", 200),
    ("operatorSetOrgSecretModules", 200),
    ("operatorProductStats", 200),
    ("operatorReleaseOrgSso", 204),
    ("operatorPurgeOrganization", 204),
    ("operatorListAuditRegister", 200),
    ("operatorInspectAuditRegister", 200),
    ("operatorListPrivilegeRegister", 200),
    ("operatorListDestructionRegister", 200),
    ("operatorListMailSuppressions", 200),
    ("operatorLookupMailSuppression", 200),
    ("operatorSuppressMailAddress", 200),
    ("operatorLiftMailSuppression", 200),
    ("operatorGetSignupValve", 200),
    ("operatorSetSignupValve", 200),
    ("operatorListWaitlist", 200),
    ("operatorEraseWaitlistEntry", 204),
    ("operatorListFeedback", 200),
    ("operatorDeleteFeedback", 204),
];

#[tokio::test]
async fn every_contract_operation_is_exercised_by_both_founders() {
    let fake = super::fake_oidc::FakeProvider::start().await;
    let smtp = super::fake_smtp::FakeSmtp::start_on(0).await;
    let anthropic = FakeAnthropic::start().await;
    let geo = FakeGeo::start().await;
    let sns = super::fake_sns::FakeSns::start().await;
    let bridge = super::fake_accounting::FakeAccounting::start().await;
    let settings = bridge.settings();
    let site = super::fake_web::FakeWeb::start().await;
    let s3 = super::fake_s3::FakeS3::start().await;
    let server = parity_setup(&fake, &smtp, &anthropic, &geo, &sns, &s3)
        .configure(move |config| {
            config.accounting_data = settings;
            config.webhooks.reader_allow_private_addresses = true;
        })
        .start()
        .await;
    let fakes = Fakes {
        oidc: &fake,
        smtp: &smtp,
        sns: &sns,
        site: &site.url,
    };
    let mut first = Case::founder(&server, &smtp, "parity-first", Vec::new()).await;
    exercise_all(&mut first, &server, &fakes).await;
    let mut second = Case::founder(&server, &smtp, "parity-other", first.identifiers).await;
    exercise_all(&mut second, &server, &fakes).await;
    assert_operator_parity(
        &mut first.seen,
        &mut second.seen,
        &first.responses,
        &second.responses,
    );
    server.teardown().await;
    smtp.stop().await;
    anthropic.stop();
}

fn assert_operator_parity(
    first_seen: &mut BTreeMap<&'static str, u16>,
    second_seen: &mut BTreeMap<&'static str, u16>,
    first_responses: &BTreeMap<&'static str, Vec<Value>>,
    second_responses: &BTreeMap<&'static str, Vec<Value>>,
) {
    assert_eq!(
        first_seen.remove("setUserAdmin"),
        Some(200),
        "first founder has instance authority"
    );
    assert_eq!(
        second_seen.remove("setUserAdmin"),
        Some(403),
        "later founder has only organization authority"
    );
    for (op, expected_ok) in OPERATOR_STATUSES {
        assert_eq!(
            first_seen.remove(op),
            Some(expected_ok),
            "first founder has SaaS operator authority for {op}"
        );
        assert_eq!(
            second_seen.remove(op),
            Some(403),
            "later founder has only organization authority for {op}"
        );
    }
    assert_eq!(
        first_seen, second_seen,
        "all operations return the same successful status in each organization"
    );
    for (operation, responses) in first_responses {
        assert_eq!(
            responses, &second_responses[operation],
            "{operation} returns the same fields and collection contents in both organizations"
        );
    }
}

/// The fakes of the services the server calls, as the sweep asks them.
struct Fakes<'a> {
    oidc: &'a super::fake_oidc::FakeProvider,
    smtp: &'a super::fake_smtp::FakeSmtp,
    sns: &'a super::fake_sns::FakeSns,
    site: &'a str,
}

/// Asks every operation of the contract as `case`'s founder, and checks that none was
/// left out. For the second founder both founders' cards hold the word searched for:
/// what is the first's is forbidden to the second, as everywhere here.
async fn exercise_all(case: &mut Case, server: &TestServer, fakes: &Fakes<'_>) {
    trash_valve::exercise_trash(case, server).await;
    actions::exercise(case).await;
    card_templates::exercise(case).await;
    sites::exercise(case).await;
    search_content(case).await;
    ask_the_assistant(case).await;
    exercise_spaces_and_boards(case).await;
    lifecycle::exercise(case, server).await;
    reader::exercise(case, fakes.site).await;
    library::exercise(case, server).await;
    library_sync::exercise(case, server).await;
    seals::exercise(case, server).await;
    synced_blocks::exercise(case).await;
    inline_comments::exercise(case).await;
    journals::exercise(case, server).await;
    routines::exercise(case).await;
    accounting::exercise(case, server).await;
    catalogs::exercise(case).await;
    appearances::exercise(case, fakes.site).await;
    service::exercise(case, server, fakes.oidc, fakes.smtp).await;
    mail_events::exercise(case, server, fakes.sns).await;
    case.assert_complete();
}

/// The founder's diary, webhooks, trips and flashcards, and what boards compute and book.
async fn exercise_spaces_and_boards(case: &mut Case) {
    keep_a_diary(case).await;
    keep_webhooks(case).await;
    trips::exercise(case).await;
    knowledge::exercise(case).await;
    fsrs::exercise(case).await;
    goals::exercise(case).await;
    boards::computed(case).await;
    boards::booking(case).await;
}

/// The server both founders sign up on, with the fakes of the services it calls.
fn parity_setup(
    fake: &super::fake_oidc::FakeProvider,
    smtp: &super::fake_smtp::FakeSmtp,
    anthropic: &FakeAnthropic,
    geo: &FakeGeo,
    sns: &super::fake_sns::FakeSns,
    s3: &super::fake_s3::FakeS3,
) -> Setup {
    // Files are kept in a bucket, so that the server signs uploads to it.
    let mut bucket = s3.config();
    bucket.public_url = format!("http://{}/{}", s3.endpoint(), bucket.bucket);
    Setup::local_mode()
        .s3(bucket)
        .trusting_oidc_provider(&fake.certificate_der)
        .smtp(smtp.settings())
        .ai(anthropic.settings())
        .geo(geo.settings())
        .mail_events(mail_events::settings(sns))
        .configure(open)
        .configure(identity::configure)
        // An endpoint at a loopback address, to which nothing is posted: the tests
        // work off the deliveries by hand. The identity cases' key seals its secret.
        .configure(|config| config.webhooks.webhook_allow_private_addresses = true)
        .configure(|config| config.mail.email_verification = true)
        .on_an_empty_database()
        .with_templates()
}

/// The founder searches what cards say, where the cards of either organization hold the
/// word searched for (`secret`).
async fn search_content(case: &mut Case) {
    let title = format!("{} secret", case.label);
    let board = case
        .run(
            "createBoard",
            &[],
            json!({"title": title, "visibility": "private"}),
        )
        .await
        .value();
    let board = case.remember(&board, "id");
    let card = case
        .run(
            "createCard",
            &[("boardId", &board)],
            json!({"title": title}),
        )
        .await
        .value();
    let card = case.remember(&card, "id");
    case.present("searchWorkspaceContent", &[], &card).await;
}

/// The founder, who administers the organization, turns its assistant on with the
/// operator's key, tries the key, and asks about a card: the fake answers both
/// organizations alike, and is asked about the founder's card alone.
async fn ask_the_assistant(case: &mut Case) {
    let title = format!("{} plan", case.label);
    let board = case
        .run(
            "createBoard",
            &[],
            json!({
                "title": title,
                "visibility": "private",
                "cardProperties": [{"id": "prop-summary", "name": "Summary", "type": "text"}],
            }),
        )
        .await
        .value();
    let board = case.remember(&board, "id");
    let card = case
        .run(
            "createCard",
            &[("boardId", &board)],
            json!({"title": title, "bodyMarkdown": format!("{} roadmap details", case.label)}),
        )
        .await
        .value();
    let card = case.remember(&card, "id");
    case.run("getOrgAiSettings", &[], json!({})).await;
    case.run("putOrgAiSettings", &[], json!({"enabled": true}))
        .await;
    case.run("testOrgAi", &[], json!({})).await;
    case.run("getOrgEmbeddings", &[], json!({})).await;
    case.run("putOrgEmbeddings", &[], json!({"provider": "hosted"}))
        .await;
    case.run("testOrgEmbeddings", &[], json!({})).await;
    case.run("getAiStatus", &[], json!({})).await;
    let asked = json!({"containerId": board, "blockId": card, "action": "summarize"});
    case.run("aiAssist", &[], asked).await;
    let qa = case
        .run(
            "aiAskWorkspace",
            &[],
            json!({"question": format!("{} roadmap details", case.label)}),
        )
        .await
        .value();
    let ours: Vec<Value> = case
        .client
        .get(&format!("/w/{}/containers", case.workspace))
        .await
        .ok_json();
    let ours: BTreeSet<&str> = ours.iter().filter_map(|c| c["id"].as_str()).collect();
    let cited = qa["citations"].as_array().expect("citations");
    assert!(
        cited.iter().any(|c| c["blockId"] == card),
        "workspace AI Q&A cites this organization's card: {qa}"
    );
    assert!(
        cited.iter().all(|c| c["containerId"]
            .as_str()
            .is_some_and(|id| ours.contains(id))),
        "workspace AI Q&A cites nothing of another organization: {qa}"
    );
    let autofill = case
        .run(
            "aiAutofillBoard",
            &[("boardId", &board)],
            json!({"cardIds": [card], "propertyId": "prop-summary", "preset": "summary"}),
        )
        .await
        .value();
    assert_eq!(
        autofill["items"][0]["status"], "updated",
        "board AI autofill must update the target card property"
    );
}

/// The founder keeps a diary in the space of their own, which alone has diaries: every
/// operation on a diary and on its entries, there and not in the workspace of the
/// organization.
async fn keep_a_diary(case: &mut Case) {
    let listed: Vec<UserWorkspace> = case.client.get("/users/me/workspaces").await.ok_json();
    let own = listed
        .into_iter()
        .find(|workspace| workspace.kind == OrgKind::Personal)
        .expect("the founder's own space");
    case.identifiers
        .extend([own.id.clone(), own.org_id.clone()]);
    let diaries = format!("/w/{}/diaries", own.id);
    let title = format!("{} diary", case.label);
    let ask = async |case: &mut Case, operation, method: Method, path: &str, body: Value| {
        let request = case.client.request(method, path).json(&body);
        case.send(operation, request).await.value()
    };
    let (get, post) = (Method::GET, Method::POST);
    let diary = ask(
        case,
        "createDiary",
        post.clone(),
        &diaries,
        json!({"title": title}),
    )
    .await;
    let diary_id = case.remember(&diary, "id");
    let diary = format!("{diaries}/{diary_id}");
    ask(case, "getDiaries", get.clone(), &diaries, json!({})).await;
    import_dayone_in_own_space(case, &own.id, &diary_id).await;
    let written = json!({"date": "2024-02-29", "mood": "good", "weather": title});
    let entries = format!("{diary}/entries");
    let made = ask(case, "createDiaryEntry", post.clone(), &entries, written).await;
    let entry = format!("{entries}/{}", case.remember(&made, "id"));
    let body = json!({"readAt": made["updatedAt"], "body": {
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": title}]}],
    }});
    ask(case, "patchDiaryEntry", Method::PATCH, &entry, body).await;
    let versions = format!("{entry}/body-versions");
    for (operation, method, path) in [
        ("getDiaryEntry", &get, entry.clone()),
        (
            "getDiaryDays",
            &get,
            format!("{diary}/days?from=2024-02-01&to=2024-02-29"),
        ),
        ("getDiaryEntriesOn", &get, format!("{diary}/days/02-29")),
        ("getDiaryRuns", &get, format!("{diary}/runs")),
        ("getDiaryEntryBodyVersions", &get, versions.clone()),
        ("keepDiaryEntryBodyVersion", &post, versions.clone()),
        ("getDiaryEntryBodyVersion", &get, format!("{versions}/1")),
        (
            "restoreDiaryEntryBodyVersion",
            &post,
            format!("{versions}/1/restore"),
        ),
    ] {
        ask(case, operation, method.clone(), &path, json!({})).await;
    }
    let deleted = case.client.request(Method::DELETE, &entry);
    case.send("deleteDiaryEntry", deleted).await;
    let trash = format!("{diary}/trash/entries");
    ask(case, "getDeletedDiaryEntries", get, &trash, json!({})).await;
    let back = format!("{entry}/restore");
    ask(case, "restoreDiaryEntry", post, &back, json!({})).await;
}

async fn import_dayone_in_own_space(case: &mut Case, own_workspace_id: &str, diary_id: &str) {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use sha2::{Digest as _, Sha256};
    use std::io::Write as _;

    let journal = json!({
        "entries": [{
            "uuid": "D1-PARITY",
            "creationDate": "2024-03-01T10:00:00Z",
            "timeZone": "Asia/Seoul",
            "text": format!("{} dayone entry", case.label),
        }]
    });
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("Journal.json", opts).expect("start file");
        zip.write_all(journal.to_string().as_bytes())
            .expect("write journal");
        zip.finish().expect("finish zip");
    }
    let zip_bytes = cursor.into_inner();
    let meta = format!(
        "purpose {},filename {}",
        STANDARD.encode("import"),
        STANDARD.encode("dayone.zip"),
    );
    let uploads_path = format!("/w/{own_workspace_id}/uploads");
    let created = Client::send(
        case.client
            .request(Method::POST, &uploads_path)
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", zip_bytes.len().to_string())
            .header("Upload-Metadata", meta),
    )
    .await;
    assert!(created.status.is_success(), "{}", created.text());
    let upload_id = created.header("fvoci-upload-id");
    case.identifiers.push(upload_id.clone());
    let checksum = format!("sha256 {}", STANDARD.encode(Sha256::digest(&zip_bytes)));
    let patched = Client::send(
        case.client
            .request(Method::PATCH, &format!("{uploads_path}/{upload_id}"))
            .header("Tus-Resumable", "1.0.0")
            .header("Content-Type", "application/offset+octet-stream")
            .header("Upload-Offset", "0")
            .header("Upload-Checksum", checksum)
            .body(zip_bytes),
    )
    .await;
    assert!(patched.status.is_success(), "{}", patched.text());
    let import_req = case
        .client
        .request(
            Method::POST,
            &format!("/w/{own_workspace_id}/diaries/import"),
        )
        .json(&json!({"diaryId": diary_id, "uploadId": upload_id}));
    case.send("importDiaryDayOne", import_req).await;
}

/// The founder keeps a webhook endpoint of their organization: registers it, finds it,
/// changes it, rotates its secret, sends it a test, reads its log, posts the test again
/// and deletes it.
async fn keep_webhooks(case: &mut Case) {
    let url = format!("http://127.0.0.1:9/{}", case.label);
    let new = json!({"url": url, "events": ["card.created"], "description": "parity"});
    let issued = case.run("createWebhook", &[], new).await.value();
    let id = case.remember(&issued["endpoint"], "id");
    let endpoint = [("webhookId", id.as_str())];
    case.present("listWebhooks", &[], &id).await;
    case.present("getWebhook", &endpoint, &url).await;
    let patch = json!({"description": "parity, changed"});
    case.run("patchWebhook", &endpoint, patch).await;
    case.run("rotateWebhookSecret", &endpoint, json!({})).await;
    let event = case.run("testWebhook", &endpoint, json!({})).await.value();
    let event_id = case.remember(&event, "id");
    case.present("listWebhookDeliveries", &endpoint, &event_id)
        .await;
    let delivery = [("webhookId", id.as_str()), ("eventId", event_id.as_str())];
    case.run("redeliverWebhook", &delivery, json!({})).await;
    case.run("deleteWebhook", &endpoint, json!({})).await;
}

/// Whether `text` is what a passkey's ceremony names by an `id` rather than an
/// identifier of the store's: an account's handle (16 bytes) or a credential (32), each
/// unpadded base64url.
fn is_ceremony_bytes(text: &str) -> bool {
    matches!(text.len(), 22 | 43)
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Keep response semantics while replacing generated identifiers, times and the
/// fixture's founder label. Instance administrator status and instance-org `OpenCode`
/// eligibility deliberately differ between the first and later founders.
fn comparable_response(value: &Value, field: &str, founder: &str) -> Value {
    if field == "isAdmin" {
        return json!("<instance-role>");
    }
    if field == "opencodeAllowed" {
        return json!("<instance-org-opencode>");
    }
    match value {
        // The times of a booking page's slots count from the moment it is read.
        Value::Number(_)
            if field.ends_with("At")
                || matches!(
                    field,
                    "deleteAfter" | "purgeAfter" | "start" | "end" | "slotStart" | "slotEnd"
                ) =>
        {
            json!("<time>")
        }
        Value::String(text)
            if uuid::Uuid::try_parse(text).is_ok()
                // A URL the server signs carries its key, time and signature.
                || (field == "url" && text.contains("X-Amz-Signature="))
                || (field == "id" && is_ceremony_bytes(text))
                || text
                    .strip_prefix("hl-")
                    .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok())
                || matches!(
                    field,
                    "challenge"
                        | "token"
                        | "secret"
                        | "tokenPrefix"
                        | "verificationToken"
                        | "fileId"
                        | "uploadId"
                        | "etag"
                        | "authorizationUrl"
                        | "redirectUri"
                        | "httpsUrl"
                        | "webcalUrl"
                        | "contentSha256"
                        | "expectedSha256"
                        | "computedSha256"
                        | "sha256"
                        | "sealedAtRfc3339"
                ) =>
        {
            json!("<generated>")
        }
        Value::String(text) => json!(text.replace(founder, "<founder>")),
        Value::Array(values) => {
            let mut values: Vec<_> = values
                .iter()
                .map(|value| comparable_response(value, field, founder))
                .collect();
            values.sort_by_cached_key(Value::to_string);
            Value::Array(values)
        }
        // The computed values of a board, and those of a formula tried on it, are named by
        // their card's identifier.
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let by_card = matches!(field, "cards" | "values");
                    let named = if by_card && uuid::Uuid::try_parse(key).is_ok() {
                        "<generated>".to_owned()
                    } else {
                        key.clone()
                    };
                    (named, comparable_response(value, key, founder))
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

fn contract() -> &'static Value {
    static CONTRACT: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../contracts/openapi.json"
        )))
        .expect("contract JSON")
    });
    &CONTRACT
}

fn with_query(builder: RequestBuilder, key: &str, value: &str) -> RequestBuilder {
    let (client, request) = builder.build_split();
    let mut request = request.expect("a valid test request");
    request.url_mut().query_pairs_mut().append_pair(key, value);
    RequestBuilder::from_parts(client, request)
}

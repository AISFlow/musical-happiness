//! The AI assistant over HTTP, against a fake Anthropic API on the loopback interface:
//! what it suggests about a card and a wiki page, whose key it uses (the organization's
//! before the operator's), the hourly limits, the stream of server-sent events, how a
//! key is stored and tried, and that nothing of a diary is ever sent: the fake counts
//! every request it is sent.

use fvoci_model::{
    AiAssistResult, AiKeySource, AiStatus, AiTestOutcome, AuditAction, AuditRecord,
    AuditSettingChange as Setting, OrgAiSettingsView, OrgAiTestResult,
};
use fvoci_server::config::Configuration;
use fvoci_server::config::ai::AiSettings;
use fvoci_store::{ApiKeyChange, OrgAiChange};
use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, ROOT_WS, Setup, TestServer, UNKNOWN_ID};
use crate::fake_anthropic::{
    ANSWERING_MODEL, DELTAS, FakeAnthropic, Mode, OPERATOR_KEY, UNKNOWN_MODEL,
};
use crate::oidc::{org_of, secret_key};
use crate::steps::Steps;

/// The organization's own key.
pub(crate) const ORG_KEY: &str = "sk-ant-org-key-fedcba9876543210wxyz";

/// What the card, the page, and the course unit say.
const CARD_TEXT: &str = "배포 전에 문서를 정리한다";
const PAGE_TEXT: &str = "회의에서 정한 일을 적는다";
const UNIT_TEXT: &str = "소유권과 빌림의 핵심 규칙을 익힌다";

/// The answer the fake streams, whole.
fn the_answer() -> String {
    DELTAS.concat()
}

pub(crate) fn with_key(config: &mut Configuration) {
    config.secret_key = Some(secret_key());
}

/// A server whose assistant is pointed at the fake, with `user1`, who administers the
/// organization, and `user2`, a member of it; and the organization's identifier.
pub(crate) async fn server_with(settings: AiSettings) -> (TestServer, String) {
    let setup = Setup::local_mode().ai(settings).configure(with_key);
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    (ts, org_id)
}

/// A card or a page: the workspace's path, its container and the block.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    pub(crate) ws: String,
    pub(crate) container: String,
    pub(crate) block: String,
}

fn body_of(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

/// What `client` makes at `path` of `body`: its identifier.
async fn made(client: &Client, path: &str, body: &Value) -> String {
    let made: Value = client.post(path, body).await.created_json();
    id_of(&made)
}

/// The block of a container of the workspace at `ws`.
fn placed(ws: &str, container: String, block: String) -> Place {
    Place {
        ws: ws.to_owned(),
        container,
        block,
    }
}

/// Lets the user `user_id` into the container of `place` with `role`.
async fn let_in(admin: &Client, place: &Place, user_id: &str, role: &str) {
    let members = format!("{}/containers/{}/members", place.ws, place.container);
    let member = json!({"userId": user_id, "role": role});
    admin.post(&members, &member).await.check_ok();
}

/// A private board of the workspace at `ws` made by `client`, with a card that says
/// [`CARD_TEXT`].
pub(crate) async fn a_card(client: &Client, ws: &str) -> Place {
    let board = json!({"title": "계획", "visibility": "private"});
    let container = made(client, &format!("{ws}/boards"), &board).await;
    let card = json!({"title": "배포 계획", "bodyMarkdown": CARD_TEXT});
    let cards = format!("{ws}/boards/{container}/cards");
    let block = made(client, &cards, &card).await;
    placed(ws, container, block)
}

/// A private wiki of the workspace at `ws` made by `client`, with a page that says
/// [`PAGE_TEXT`].
pub(crate) async fn a_page(client: &Client, ws: &str) -> Place {
    let wiki = json!({"title": "위키", "visibility": "private"});
    let container = made(client, &format!("{ws}/wikis"), &wiki).await;
    let pages = format!("{ws}/wikis/{container}/pages");
    let page = client.post(&pages, &json!({"title": "회의록"})).await;
    let page: Value = page.created_json();
    let block = id_of(&page);
    let body = json!({"body": body_of(PAGE_TEXT), "readAt": page["updatedAt"]});
    let at = format!("{pages}/{block}");
    client.patch(&at, &body).await.check_ok();
    placed(ws, container, block)
}

/// A private course of the workspace at `ws` made by `client`, with a chapter and a unit
/// that says [`UNIT_TEXT`]. Returns `(unit, chapter)`.
async fn a_course_unit(client: &Client, ws: &str) -> (Place, Place) {
    let course = json!({"title": "러스트 입문", "visibility": "private"});
    let container = made(client, &format!("{ws}/courses"), &course).await;
    let units = format!("{ws}/courses/{container}/units");
    let chapter = json!({"kind": "chapter", "parentId": "", "title": "1주차"});
    let chapter_id = made(client, &units, &chapter).await;
    let unit = json!({"kind": "unit", "parentId": chapter_id, "title": "소유권"});
    let unit: Value = client.post(&units, &unit).await.created_json();
    let unit_id = id_of(&unit);
    let body = json!({"body": body_of(UNIT_TEXT), "readAt": unit["updatedAt"]});
    let at = format!("{units}/{unit_id}");
    client.patch(&at, &body).await.check_ok();
    let unit = placed(ws, container.clone(), unit_id);
    (unit, placed(ws, container, chapter_id))
}

/// What a request about `place` asks, with `action`.
pub(crate) fn asked(place: &Place, action: &str) -> Value {
    json!({"containerId": place.container, "blockId": place.block, "action": action})
}

/// Asks the assistant about `place`, as JSON.
pub(crate) async fn assist(client: &Client, place: &Place, action: &str) -> ApiResponse {
    let to = format!("{}/ai/assist", place.ws);
    client.post(&to, &asked(place, action)).await
}

/// Asks the assistant about `place`, for server-sent events.
async fn assist_streamed(client: &Client, place: &Place, action: &str) -> ApiResponse {
    let request = client.request(Method::POST, &format!("{}/ai/assist", place.ws));
    let request = request.header("accept", "text/event-stream");
    Client::send(request.json(&asked(place, action))).await
}

/// Sets the organization's assistant as its administrator does.
pub(crate) async fn set(client: &Client, org_id: &str, change: &Value) -> OrgAiSettingsView {
    let ai = format!("/org/{org_id}/ai");
    client.put(&ai, change).await.ok_json()
}

/// What a stream says of an answer that failed with `status`, for `reason`.
fn failed(status: u16, reason: &str) -> Value {
    json!({"status": status, "reason": reason})
}

/// The events of a stream: each name with its data. A comment (`: ping`) is no event.
fn events_of(response: &ApiResponse) -> Vec<(String, Value)> {
    events_in(&response.text())
}

/// The events of the text of a stream.
fn events_in(text: &str) -> Vec<(String, Value)> {
    let blocks = text.split("\n\n").filter(|block| !block.trim().is_empty());
    let events = blocks.filter(|block| !block.lines().all(|line| line.starts_with(':')));
    let event = |block: &str| {
        let line = |prefix: &str| block.lines().find_map(|line| line.strip_prefix(prefix));
        let name = line("event: ").expect("a named event");
        let data = line("data: ").expect("data");
        let data: Value = serde_json::from_str(data).expect("JSON data");
        (name.to_owned(), data)
    };
    events.map(event).collect()
}

/// The text of the frame named `name`, once its blank line has come; `None` while the
/// bytes stop before it, or do not hold it at all. Only whole frames are decoded: a
/// chunk of the stream may end inside a Korean character or an `event:` line.
fn frame_named<'b>(bytes: &'b [u8], name: &str) -> Option<&'b str> {
    let mut windows = bytes.windows(name.len());
    let at = windows.position(|window| window == name.as_bytes())?;
    let end = bytes[at..].windows(2).position(|pair| pair == b"\n\n")?;
    std::str::from_utf8(&bytes[at..at + end + 2]).ok()
}

#[tokio::test]
async fn a_card_and_a_page_are_answered_with_the_organizations_key_before_the_operators() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    let card = a_card(admin, ROOT_WS).await;
    let page = a_page(admin, ROOT_WS).await;
    let status: AiStatus = admin.get(&format!("{ROOT_WS}/ai")).await.ok_json();
    assert!(!status.available, "off until an administrator turns it on");
    let off = assist(admin, &card, "summarize").await;
    off.check_status(StatusCode::FORBIDDEN);
    assert_eq!(off.error_reason(), "ai_disabled");
    assert_eq!(fake.count(), 0, "nothing is sent while it is off");

    let on = set(admin, &org_id, &json!({"enabled": true})).await;
    assert_eq!(on.effective_source, AiKeySource::Operator);
    assert!(on.operator_key_available && !on.has_org_api_key);
    let status: AiStatus = admin.get(&format!("{ROOT_WS}/ai")).await.ok_json();
    assert!(status.available);
    let answered: AiAssistResult = assist(admin, &card, "checklist").await.ok_json();
    assert_eq!(answered.result, the_answer());
    assert_eq!(answered.model, ANSWERING_MODEL);
    let usage = answered.usage.expect("the counts");
    assert_eq!((usage.input_tokens, usage.output_tokens), (42, 7));
    let sent = fake.last();
    let asked_of = (sent.method.as_str(), sent.path.as_str());
    assert_eq!(asked_of, ("POST", "/v1/messages"));
    assert_eq!(sent.api_key.as_deref(), Some(OPERATOR_KEY));
    assert_eq!(sent.version.as_deref(), Some("2026-10-21"));
    let beta = Some("server-side-fallback-2026-07-01");
    assert_eq!(sent.beta.as_deref(), beta);
    assert_eq!(sent.body["model"], "claude-opus-5-5", "the default model");
    assert_eq!(sent.body["stream"], true);
    assert_eq!(sent.body["fallbacks"], "default");
    let message = sent.body["messages"][0]["content"].as_str().expect("text");
    let has = |text: &str| message.contains(text);
    assert!(has(CARD_TEXT) && has("배포 계획"), "{message}");
    let system = sent.body["system"].as_str().expect("text");
    assert!(system.contains("- [ ] "));

    let keyed = set(admin, &org_id, &json!({"enabled": true, "apiKey": ORG_KEY})).await;
    assert_eq!(keyed.effective_source, AiKeySource::Org);
    assert_eq!(keyed.key_hint, "…wxyz");
    assert!(keyed.has_org_api_key);
    let answered: AiAssistResult = assist(admin, &page, "summarize").await.ok_json();
    assert_eq!(answered.result, the_answer());
    let sent = fake.last();
    let key = sent.api_key.as_deref();
    assert_eq!(key, Some(ORG_KEY), "the org's key first");
    let message = sent.body["messages"][0]["content"].as_str().expect("text");
    let has = |text: &str| message.contains(text);
    assert!(has(PAGE_TEXT) && has("회의록"), "{message}");

    let read = admin.get(&format!("/org/{org_id}/ai")).await;
    assert!(!read.text().contains(ORG_KEY), "{}", read.text());
    let stored = ts.app.store().org_ai_settings().await.expect("stored");
    let sealed = stored.sealed_api_key.expect("a sealed key");
    assert!(!sealed.contains(ORG_KEY) && !sealed.contains("wxyz"));
    let records: Vec<AuditRecord> = admin.get(&format!("/org/{org_id}/audit")).await.ok_json();
    let ai_changes: Vec<_> = records
        .iter()
        .filter_map(|r| (r.action == AuditAction::OrgAiUpdated).then_some(r.changes.as_slice()))
        .collect();
    let want = [&[Setting::KeySet][..], &[Setting::Enabled][..]];
    assert_eq!(ai_changes, want);
    let audit = serde_json::to_string(&records).expect("JSON");
    assert!(!audit.contains(ORG_KEY) && !audit.contains("wxyz"));

    let clear = json!({"enabled": true, "clearApiKey": true});
    let cleared = set(admin, &org_id, &clear).await;
    assert_eq!(cleared.effective_source, AiKeySource::Operator);
    assert_eq!(cleared.key_hint, "");
    assist(admin, &card, "improve").await.check_ok();
    assert_eq!(fake.last().api_key.as_deref(), Some(OPERATOR_KEY));
    assert_eq!(fake.count(), 3);
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn a_member_reads_with_the_assistant_and_an_administrator_alone_sets_it() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let (admin, member) = (&ts.client, &ts.client2);
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    // Not on the board: it is not there for the member, and nothing is sent.
    assist(member, &card, "summarize").await.check_not_found();
    let member_id = member.me().await.id;
    let_in(admin, &card, &member_id, "viewer").await;
    assert_eq!(fake.count(), 0);
    let answered: AiAssistResult = assist(member, &card, "summarize").await.ok_json();
    assert_eq!(answered.result, the_answer(), "a viewer is answered");
    // A block of another container, or of none, is not there.
    let other = a_card(admin, ROOT_WS).await.container;
    let elsewhere = placed(ROOT_WS, other, card.block.clone());
    let refused = assist(admin, &elsewhere, "summarize").await;
    refused.check_not_found();
    let nothing = placed(ROOT_WS, card.container.clone(), UNKNOWN_ID.to_owned());
    assist(admin, &nothing, "summarize").await.check_not_found();
    assert_eq!(fake.count(), 1);
    let mut steps = Steps::of(&ts);
    steps.name("org", &org_id);
    let refused = r#"
member: GET /org/{org}/ai => 404
member: PUT /org/{org}/ai {"enabled": false} => 404
member: POST /org/{org}/ai/test {} => 404
PUT /org/{org}/ai {"enabled": true, "apiKey": "has spaces"} => 400 | at /apiKey
"#;
    steps.run(refused).await;
    let both = json!({"enabled": true, "apiKey": ORG_KEY, "clearApiKey": true});
    let both = admin.put(&format!("/org/{org_id}/ai"), &both).await;
    both.check_bad_request();
    assert!(!both.text().contains(ORG_KEY), "{}", both.text());
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn the_limits_hold_for_a_person_and_for_the_organization() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 2,
        ai_requests_per_org_hour: 3,
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let (admin, member) = (&ts.client, &ts.client2);
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    let member_id = member.me().await.id;
    let_in(admin, &card, &member_id, "editor").await;
    for _ in 0..2 {
        assist(admin, &card, "summarize").await.check_ok();
    }
    let personal = assist(admin, &card, "summarize").await;
    personal.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(personal.error_reason(), "ai_rate_limited");
    let wait: u64 = personal.header("retry-after").parse().expect("seconds");
    assert!((1..=3600).contains(&wait), "{wait}");
    assist(member, &card, "summarize").await.check_ok();
    let together = assist(member, &card, "summarize").await;
    together.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(together.error_reason(), "ai_rate_limited");
    assert_eq!(fake.count(), 3, "a refused request is not sent");
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn the_answer_streams_as_events_and_a_stream_that_breaks_off_says_so() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    let streamed = assist_streamed(admin, &card, "improve").await;
    streamed.check_ok();
    assert_eq!(streamed.header("content-type"), "text/event-stream");
    assert_eq!(streamed.header("cache-control"), "no-store");
    let events = events_of(&streamed);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["delta", "delta", "done"]);
    assert_eq!(events[0].1, json!({"text": DELTAS[0]}));
    assert_eq!(events[1].1, json!({"text": DELTAS[1]}));
    assert_eq!(events[2].1["result"], the_answer());
    assert_eq!(events[2].1["model"], ANSWERING_MODEL);
    assert_eq!(events[2].1["truncated"], false);
    assert!(
        streamed.text().starts_with(": ping\n\n"),
        "the provider's ping is passed on, before the first piece: {}",
        streamed.text()
    );

    // An answer that stopped at its length is done, and says it is a beginning.
    fake.set_mode(Mode::Cut);
    let events = events_of(&assist_streamed(admin, &card, "improve").await);
    let (name, done) = events.last().expect("an event");
    assert_eq!((name.as_str(), &done["truncated"]), ("done", &json!(true)));
    assert_eq!(done["result"], the_answer());
    let whole: AiAssistResult = assist(admin, &card, "improve").await.ok_json();
    assert!(whole.truncated, "{whole:?}");

    fake.set_mode(Mode::BreakOff);
    let broken = assist_streamed(admin, &card, "improve").await;
    broken.check_ok();
    let events = events_of(&broken);
    assert_eq!(events.last().map(|(name, _)| name.as_str()), Some("error"));
    let last = events.last().map(|(_, data)| data.clone());
    assert_eq!(last, Some(failed(503, "ai_unavailable")));
    let whole = assist(admin, &card, "improve").await;
    whole.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(whole.error_reason(), "ai_unavailable");

    fake.set_mode(Mode::Refuse);
    let declined = assist(admin, &card, "improve").await;
    declined.check_status(StatusCode::CONFLICT);
    assert_eq!(declined.error_reason(), "ai_refused");
    let events = events_of(&assist_streamed(admin, &card, "improve").await);
    let last = events.last().map(|(_, data)| data.clone());
    assert_eq!(last, Some(failed(409, "ai_refused")));
    let done = events.iter().any(|(name, _)| name == "done");
    assert!(!done, "a declined answer is not done");

    for status in [401, 404, 429, 500, 529] {
        fake.set_mode(Mode::Status(status));
        let failed = assist_streamed(admin, &card, "improve").await;
        failed.check_status(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(failed.error_reason(), "ai_unavailable", "{status}");
        assert!(!failed.text().contains("what the fake says"));
    }
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn a_provider_that_falls_silent_is_not_waited_for() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(AiSettings {
        timeout: Duration::from_millis(300),
        ..fake.settings()
    })
    .await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    fake.set_mode(Mode::Stall);
    let whole = assist(admin, &card, "summarize").await;
    whole.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(whole.error_reason(), "ai_unavailable");
    let streamed = assist_streamed(admin, &card, "summarize").await;
    streamed.check_ok();
    let events = events_of(&streamed);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["delta", "error"], "{}", streamed.text());
    assert_eq!(events[1].1, failed(503, "ai_unavailable"));
    // While the provider says nothing, the reader is sent a comment (a third of the
    // silence it may keep here, 15 seconds on a server).
    let text = streamed.text();
    let (_, after_the_delta) = text.split_once("event: delta").expect("a delta");
    assert!(
        after_the_delta.contains(": ping\n\n"),
        "a comment keeps the quiet stream alive: {after_the_delta}"
    );
    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// A silence of the provider ends the answer at the end of the silence it may keep, not
/// of the whole the answer may take: with five seconds for the whole and 300 ms of
/// silence, the reader is told of the error well before five seconds, after comments
/// that kept the quiet stream alive (a third of the silence each).
#[tokio::test]
async fn the_silence_ends_an_answer_before_its_whole_time() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(AiSettings {
        timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_millis(300),
        ..fake.settings()
    })
    .await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    fake.set_mode(Mode::Stall);
    let asked = std::time::Instant::now();
    let streamed = assist_streamed(admin, &card, "summarize").await;
    let took = asked.elapsed();
    streamed.check_ok();
    let events = events_of(&streamed);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["delta", "error"], "{}", streamed.text());
    assert_eq!(events[1].1, failed(503, "ai_unavailable"));
    assert!(
        took < Duration::from_secs(3),
        "ended by the silence, not the whole: {took:?}"
    );
    let text = streamed.text();
    let (_, after_the_delta) = text.split_once("event: delta").expect("a delta");
    let quiet = after_the_delta.split_once("event: error");
    let (quiet, _) = quiet.expect("an error after the delta");
    assert!(
        quiet.contains(": ping\n\n"),
        "a comment between the delta and the error: {after_the_delta}"
    );
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn a_reader_who_goes_away_closes_the_request_to_the_provider() {
    let fake = FakeAnthropic::start().await;
    // A silence of a minute is waited for: only the reader's going away ends this one.
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let card = a_card(admin, ROOT_WS).await;
    fake.set_mode(Mode::Stall);
    let request = admin.request(Method::POST, &format!("{}/ai/assist", card.ws));
    let request = request.header("accept", "text/event-stream");
    let request = request.json(&asked(&card, "summarize"));
    let mut streamed = request.send().await.expect("an answer");
    assert_eq!(streamed.status(), StatusCode::OK);
    // The bytes are kept whole until the frame that names the first piece is complete:
    // a chunk may end inside a Korean character or inside the `event:` line, and
    // decoding each one alone would break both.
    let mut bytes = Vec::new();
    let frame = loop {
        if let Some(frame) = frame_named(&bytes, "event: delta") {
            break frame.to_owned();
        }
        let chunk = streamed.chunk().await.expect("a chunk").expect("more");
        bytes.extend_from_slice(&chunk);
    };
    assert_eq!(events_in(&frame)[0].1, json!({"text": DELTAS[0]}));
    assert_eq!(fake.stalls_ended(), 0, "the provider is still asked");
    drop(streamed);
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while fake.stalls_ended() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(ended.is_ok(), "the request to the provider was closed");
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn a_key_is_tried_before_it_is_stored_and_never_answered() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings_without_operator_key()).await;
    let admin = &ts.client;
    let test = format!("/org/{org_id}/ai/test");
    let tried: OrgAiTestResult = admin.post(&test, &json!({})).await.ok_json();
    assert_eq!(tried.outcome, AiTestOutcome::NoKey);
    assert_eq!(fake.count(), 0, "no key, no request");
    let keyed = json!({"apiKey": ORG_KEY});
    let tried: OrgAiTestResult = admin.post(&test, &keyed).await.ok_json();
    let (outcome, source) = (tried.outcome, tried.source);
    assert_eq!((outcome, source), (AiTestOutcome::Ok, AiKeySource::Org));
    let sent = fake.last();
    let asked_of = (sent.method.as_str(), sent.path.as_str());
    assert_eq!(asked_of, ("GET", "/v1/models/claude-opus-5-5"));
    assert_eq!(sent.api_key.as_deref(), Some(ORG_KEY));
    let unknown = json!({"apiKey": ORG_KEY, "model": UNKNOWN_MODEL});
    let unknown: OrgAiTestResult = admin.post(&test, &unknown).await.ok_json();
    assert_eq!(unknown.outcome, AiTestOutcome::ModelNotFound);
    // A key pasted in the place of the model is no model's name, and is not said back.
    let ai = format!("/org/{org_id}/ai");
    let as_model = json!({"enabled": true, "model": ORG_KEY});
    let both = json!({"apiKey": ORG_KEY, "model": ORG_KEY});
    for refused in [
        admin.put(&ai, &as_model).await,
        admin.post(&test, &both).await,
    ] {
        refused.check_bad_request();
        assert_eq!(refused.refused_at(), "/model", "{}", refused.text());
        assert!(!refused.text().contains(ORG_KEY), "{}", refused.text());
    }
    fake.reject_key(ORG_KEY);
    let rejected = admin.post(&test, &json!({"apiKey": ORG_KEY})).await;
    assert!(!rejected.text().contains(ORG_KEY), "{}", rejected.text());
    assert_eq!(
        rejected.json::<OrgAiTestResult>().outcome,
        AiTestOutcome::KeyRejected
    );

    // On with no key anywhere: not configured, and nothing is sent.
    let on = set(admin, &org_id, &json!({"enabled": true})).await;
    assert_eq!(on.effective_source, AiKeySource::None);
    let card = a_card(admin, ROOT_WS).await;
    let sent_before = fake.count();
    let unconfigured = assist(admin, &card, "summarize").await;
    unconfigured.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unconfigured.error_reason(), "ai_not_configured");
    let status: AiStatus = admin.get(&format!("{ROOT_WS}/ai")).await.ok_json();
    assert!(!status.available);

    // A key sealed for something else does not open, and is not replaced.
    let admin_id = admin.me().await.id;
    let change = OrgAiChange {
        enabled: true,
        api_key: ApiKeyChange::Set {
            sealed: secret_key().seal(ORG_KEY, b"another organization"),
            hint: "…wxyz".to_owned(),
        },
        ..OrgAiChange::default()
    };
    let stored = ts.app.store().put_org_ai_settings(&change, &admin_id).await;
    stored.expect("stored");
    let unreadable = assist(admin, &card, "summarize").await;
    unreadable.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unreadable.error_reason(), "ai_key_unreadable");
    let read: OrgAiSettingsView = admin.get(&format!("/org/{org_id}/ai")).await.ok_json();
    assert!(read.has_org_api_key);
    let sent = fake.count();
    assert_eq!(sent, sent_before, "nothing is sent with no key to use");
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn without_the_servers_key_no_key_of_an_organization_is_stored() {
    let fake = FakeAnthropic::start().await;
    let setup = Setup::local_mode().ai(fake.settings());
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let ai = format!("/org/{org_id}/ai");
    let keyed = json!({"enabled": true, "apiKey": ORG_KEY});
    let refused = ts.client.put(&ai, &keyed).await;
    refused.check_status(StatusCode::CONFLICT);
    assert_eq!(refused.error_reason(), "secret_key_required");
    assert!(!refused.text().contains(ORG_KEY));
    let read: OrgAiSettingsView = ts.client.get(&ai).await.ok_json();
    assert!(!read.enabled && !read.has_org_api_key, "nothing was stored");
    // The operator's key needs no sealing.
    let on = set(&ts.client, &org_id, &json!({"enabled": true})).await;
    assert_eq!(on.effective_source, AiKeySource::Operator);
    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Every way a request may name a diary or an entry of one, with every action, from
/// the user's own space and from the organization's workspace: each is not there, as
/// what names nothing is not, and the fake is sent nothing.
#[tokio::test]
async fn nothing_of_a_diary_is_ever_sent() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    set(client, &org_id, &json!({"enabled": true})).await;
    let own = crate::own_space::own_workspace(client).await;
    let own_ws = format!("/w/{}", own.id);
    let diary = crate::diaries::a_diary(client, &own_ws).await;
    let diary_id = crate::diaries::last_of(&diary).to_owned();
    let made = crate::diaries::written(client, &diary, &json!({"date": "2024-02-29"})).await;
    let entry_id = made["id"].as_str().expect("an id").to_owned();
    let entry = format!("{diary}/entries/{entry_id}");
    crate::diaries::write_body(client, &entry, &made, "일기의 비밀").await;
    let own_card = a_card(client, &own_ws).await;
    let org_card = a_card(client, ROOT_WS).await;
    // The control: the organization's card is answered.
    assist(client, &org_card, "summarize").await.check_ok();
    assert_eq!(fake.count(), 1);

    let nowhere = placed(ROOT_WS, UNKNOWN_ID.to_owned(), UNKNOWN_ID.to_owned());
    let absent = assist(client, &nowhere, "summarize").await;
    let named = [
        (diary_id.clone(), entry_id.clone()),
        (diary_id.clone(), diary_id.clone()),
        (diary_id.clone(), own_card.block.clone()),
        (diary_id.clone(), org_card.block.clone()),
        (own_card.container.clone(), entry_id.clone()),
        (org_card.container.clone(), entry_id.clone()),
        (UNKNOWN_ID.to_owned(), entry_id.clone()),
    ];
    for ws in [own_ws.clone(), ROOT_WS.to_owned()] {
        for (container, block) in &named {
            for action in ["summarize", "improve", "checklist", "quiz"] {
                let place = placed(&ws, container.clone(), block.clone());
                for answer in [
                    assist(client, &place, action).await,
                    assist_streamed(client, &place, action).await,
                ] {
                    assert_eq!(
                        answer.status,
                        StatusCode::NOT_FOUND,
                        "{ws} {container} {block}: {}",
                        answer.text()
                    );
                    assert_eq!(answer.error_reason(), absent.error_reason());
                    assert!(!answer.text().contains("일기"), "{}", answer.text());
                }
            }
        }
    }
    // The own space has no assistant: not its card either, and its organization has no
    // administrator to turn one on.
    let own_status: AiStatus = client.get(&format!("{own_ws}/ai")).await.ok_json();
    assert!(!own_status.available);
    let in_own = assist(client, &own_card, "summarize").await;
    in_own.check_status(StatusCode::FORBIDDEN);
    assert_eq!(in_own.error_reason(), "ai_disabled");
    let own_ai = format!("/org/{}/ai", own.org_id);
    let turned = client.put(&own_ai, &json!({"enabled": true})).await;
    turned.check_not_found();
    assert_eq!(fake.count(), 1, "the fake was sent the control alone");
    for sent in fake.requests() {
        assert!(!sent.body.to_string().contains("일기의 비밀"));
    }
    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn an_improve_of_a_card_too_long_to_hold_is_refused_without_taking_a_turn() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 2,
        ai_requests_per_org_hour: 5,
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let board = json!({"title": "긴 글", "visibility": "private"});
    let container = made(admin, &format!("{ROOT_WS}/boards"), &board).await;
    let long = "가".repeat(fvoci_model::AI_MAX_CONTEXT_CHARS + 100);
    let card = json!({"title": "긴 카드", "body": body_of(&long)});
    let cards = format!("{ROOT_WS}/boards/{container}/cards");
    let block = made(admin, &cards, &card).await;
    let place = placed(ROOT_WS, container, block);

    // More refused `improve` requests than the per-user limit: each returns 400
    // `application/problem+json` at `/blockId` (`too_long`), sends nothing to the
    // provider, and consumes zero turns.
    for refused in [
        assist(admin, &place, "improve").await,
        assist_streamed(admin, &place, "improve").await,
        assist(admin, &place, "improve").await,
    ] {
        refused.check_bad_request();
        assert_eq!(refused.header("content-type"), "application/problem+json");
        let problem = refused.value();
        let errors = problem["errors"].as_array().expect("errors list");
        assert_eq!(errors.len(), 1, "{problem}");
        assert_eq!(errors[0]["pointer"], "/blockId");
        assert_eq!(errors[0]["reason"], "too_long");
    }
    assert_eq!(fake.count(), 0, "a refused rewrite sends nothing");

    // Summarizing the same oversized card still works for the full per-user allowance.
    for _ in 0..2 {
        let answered: AiAssistResult = assist(admin, &place, "summarize").await.ok_json();
        assert_eq!(answered.result, the_answer());
    }
    assert_eq!(fake.count(), 2);

    // Only the real per-user limit triggers 429.
    let limited = assist(admin, &place, "summarize").await;
    limited.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.error_reason(), "ai_rate_limited");
    assert_eq!(fake.count(), 2);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// A course unit is answered symmetrically with cards and wiki pages (JSON and SSE),
/// while chapters, unauthorized courses, mismatched containers, personal-space courses,
/// and diaries (`InShared` wall + `BlockType` guard) are blocked with zero provider calls.
#[tokio::test]
async fn a_course_unit_is_answered_while_chapters_unauthorized_courses_and_diaries_are_blocked() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let (admin, member) = (&ts.client, &ts.client2);
    set(admin, &org_id, &json!({"enabled": true})).await;

    let (unit, chapter) = a_course_unit(admin, ROOT_WS).await;

    // Authorized course editor/admin gets JSON and streamed SSE answers with unit title + body.
    let answered: AiAssistResult = assist(admin, &unit, "summarize").await.ok_json();
    assert_eq!(answered.result, the_answer());
    assert_eq!(answered.model, ANSWERING_MODEL);
    let sent = fake.last();
    let message = &sent.body["messages"][0]["content"];
    let message = message.as_str().expect("prompt content");
    let whole = message.contains(UNIT_TEXT) && message.contains("소유권");
    assert!(whole, "expected unit title and text in prompt: {message}");

    let streamed = assist_streamed(admin, &unit, "checklist").await;
    streamed.check_ok();
    let events = events_of(&streamed);
    let names: Vec<&str> = events.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["delta", "delta", "done"]);
    assert_eq!(events[2].1["result"], the_answer());
    assert_eq!(fake.count(), 2);

    // Chapters have no body and are rejected by `BlockType` match (404, zero calls).
    for answer in [
        assist(admin, &chapter, "summarize").await,
        assist_streamed(admin, &chapter, "improve").await,
    ] {
        answer.check_not_found();
    }

    // Mismatched container/block pairing is rejected (404, zero calls).
    let other_card = a_card(admin, ROOT_WS).await;
    let mismatched = placed(ROOT_WS, other_card.container, unit.block.clone());
    let refused = assist(admin, &mismatched, "summarize").await;
    refused.check_not_found();

    // Non-member of a private course cannot ask about its unit (404, zero calls).
    assist(member, &unit, "summarize").await.check_not_found();
    let calls = fake.count();
    assert_eq!(calls, 2, "blocked requests must never reach provider");

    // Non-editor (`viewer`) of the course can read-only ask AI, but still cannot mutate the unit.
    let member_id = member.me().await.id;
    let_in(admin, &unit, &member_id, "viewer").await;
    let viewer_answer: AiAssistResult = assist(member, &unit, "summarize").await.ok_json();
    assert_eq!(viewer_answer.result, the_answer(), "viewer can summarize");
    let at = format!("{ROOT_WS}/courses/{}/units/{}", unit.container, unit.block);
    let viewer_edit = member.patch(&at, &json!({"title": "무단 수정"})).await;
    viewer_edit.check_status(StatusCode::FORBIDDEN);
    assert_eq!(fake.count(), 3);

    // Personal diary entries remain 100% blocked even when cross-paired with a course container,
    // and courses in the personal own space remain disabled (`ai_disabled`).
    let own = crate::own_space::own_workspace(admin).await;
    let own_ws = format!("/w/{}", own.id);
    let diary = crate::diaries::a_diary(admin, &own_ws).await;
    let diary_id = crate::diaries::last_of(&diary).to_owned();
    let made = crate::diaries::written(admin, &diary, &json!({"date": "2024-03-01"})).await;
    let entry_id = id_of(&made);
    let entry = format!("{diary}/entries/{entry_id}");
    crate::diaries::write_body(admin, &entry, &made, "단원 테스트 일기 비밀").await;

    let (own_unit, _) = a_course_unit(admin, &own_ws).await;
    let own_unit_refused = assist(admin, &own_unit, "summarize").await;
    own_unit_refused.check_status(StatusCode::FORBIDDEN);
    assert_eq!(own_unit_refused.error_reason(), "ai_disabled");

    for ws in [own_ws.as_str(), ROOT_WS] {
        for (container, block) in [
            (&diary_id, &entry_id),
            (&unit.container, &entry_id),
            (&diary_id, &unit.block),
        ] {
            let place = placed(ws, container.clone(), block.clone());
            assist(admin, &place, "summarize").await.check_not_found();
            let streamed = assist_streamed(admin, &place, "summarize").await;
            streamed.check_not_found();
        }
    }
    assert_eq!(
        fake.count(),
        3,
        "diary entries and own-space units must never reach the AI provider"
    );
    for req in fake.requests() {
        assert!(!req.body.to_string().contains("단원 테스트 일기 비밀"));
    }

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Even when `OrgKind::Personal` has `enabled: true` seeded directly in the store
/// (bypassing the HTTP admin guard), `App::ai_key_and_model` still refuses every
/// personal-space request with `403 ai_disabled` and sends nothing to the provider.
#[tokio::test]
async fn a_personal_space_refuses_ai_even_when_enabled_in_the_store() {
    let fake = FakeAnthropic::start().await;
    let (ts, _org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    let actor_id = client.me().await.id;
    let own = crate::own_space::own_workspace(client).await;
    let own_ws = format!("/w/{}", own.id);
    let own_card = a_card(client, &own_ws).await;
    let own_page = a_page(client, &own_ws).await;
    let (own_unit, _) = a_course_unit(client, &own_ws).await;

    let own_store = ts.app.store().for_org(&own.org_id);
    let own_store = own_store.expect("personal organization store");
    let change = OrgAiChange {
        enabled: true,
        api_key: ApiKeyChange::Keep,
        ..OrgAiChange::default()
    };
    let seeded = own_store.put_org_ai_settings(&change, &actor_id).await;
    let seeded = seeded.expect("seeded personal org AI settings");
    assert!(
        seeded.into_saved().is_some_and(|saved| saved.enabled),
        "org_ai_settings.enabled must be true to exercise the OrgKind::Personal guard"
    );

    let status: AiStatus = client.get(&format!("{own_ws}/ai")).await.ok_json();
    assert!(
        !status.available,
        "personal workspace must report unavailable even when enabled in the store"
    );

    for place in [&own_card, &own_page, &own_unit] {
        for refused in [
            assist(client, place, "summarize").await,
            assist_streamed(client, place, "summarize").await,
        ] {
            refused.check_status(StatusCode::FORBIDDEN);
            assert_eq!(refused.error_reason(), "ai_disabled");
        }
    }
    assert_eq!(
        fake.count(),
        0,
        "personal space must never reach the AI provider even when enabled in the store"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

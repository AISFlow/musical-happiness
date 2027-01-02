//! What an agent writes through the MCP server: as the routes write it, kept as the
//! agent's version after the body before, added to a body people type in without
//! taking what they typed, and refused where the routes refuse it. How the steps of any
//! test call a tool ([`tool_answer`], [`protocol_error`]) is here too.

use reqwest::header::HeaderMap;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::api_tokens::agent_writing;
use crate::body_versions::versions;
use crate::card_recurrence::{chores, weekly};
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TestServer, UNKNOWN_ID};
use crate::mcp::{agent_of, call, request, send};
use crate::rooms::{QUIET, paragraphs, two_in_a_room};
use crate::steps::Steps;

/// What the result of a call of `tool` says, and its status: 200, or that of the problem.
///
/// # Panics
///
/// Panics where `isError` is no boolean: whether a call was refused is not to be guessed.
#[track_caller]
pub(crate) fn told_by(tool: &str, result: &Value) -> (StatusCode, String) {
    let said = result["content"][0]["text"].as_str().expect("a text");
    let refused = result["isError"].as_bool();
    if !refused.unwrap_or_else(|| panic!("{tool}: `isError` is no boolean")) {
        return (StatusCode::OK, said.to_owned());
    }
    let problem: Value = serde_json::from_str(said).expect("the text is JSON");
    let status = problem["status"].as_u64().map(u16::try_from);
    let status = status.expect("a status").expect("one of HTTP");
    assert!(status >= 400, "{tool} is refused with {status}");
    let status = StatusCode::from_u16(status).expect("a status of HTTP");
    (status, said.to_owned())
}

/// An answer that no route gives: it has no headers, and its path is a name. Tools are
/// called by `POST`.
pub(crate) fn plain(name: &str, (status, body): (StatusCode, String)) -> ApiResponse {
    ApiResponse {
        method: Method::POST,
        path: name.to_owned(),
        status,
        headers: HeaderMap::new(),
        body: body.into_bytes(),
    }
}

/// What a tool says to a call, or the problem it refuses it with ([`told_by`]).
pub(crate) async fn tool_answer(client: &Client, tool: &str, arguments: &Value) -> ApiResponse {
    plain(tool, told_by(tool, &call(client, tool, arguments).await))
}

/// The error of the protocol for a call that is none of the tool.
pub(crate) async fn protocol_error(client: &Client, tool: &str, arguments: &Value) -> ApiResponse {
    let params = json!({"name": tool, "arguments": arguments});
    let answer = send(client, &request("tools/call", &params)).await;
    let error = answer.value()["error"].clone();
    assert!(error.is_object(), "{tool}: the protocol refuses nothing");
    plain(tool, (answer.status, error.to_string()))
}

/// Whether one of `kept` is the agent's, named by its token.
#[track_caller]
fn check_an_agents_version(kept: &[Value]) {
    assert!(
        kept.iter()
            .any(|version| version["cause"] == "agent" && version["agentTokenName"] == "agent"),
        "{kept:?}"
    );
}

/// The steps on a server, with an `agent` that writes for `client`, and the first user's
/// private containers of each kind: `board` with a `card` of that title, `wiki` and `course`.
async fn with_an_agent(ts: &TestServer, client: &Client, title: &str) -> Steps {
    let mut steps = Steps::of(ts);
    steps.name("title", title);
    let asked = r#"
POST {ws}/boards {"visibility": "private"} => 201 | board=/id
POST {ws}/boards/{board}/cards {"title": "{title}"} => 201 | card=/id
POST {ws}/wikis {"visibility": "private", "title": "wikis"} => 201 | wiki=/id
POST {ws}/courses {"visibility": "private", "title": "courses"} => 201 | course=/id"#;
    steps.run(asked).await;
    steps.person("agent", &agent_writing(ts, client).await);
    steps
}

#[tokio::test]
async fn markdown_added_to_a_card_people_type_in_keeps_what_they_typed_and_is_the_agents() {
    let th = Setup::native().start().await.init_basic().await;
    let (table, mut one, mut two) = two_in_a_room(&th, &paragraphs(&["before"])).await;
    let epochs = (one.epoch, two.epoch);
    let unsent = one.editor().append_paragraph("typed by one");
    let mut steps = Steps::of(&th);
    steps.person("agent", &agent_writing(&th, &th.client).await);
    steps.name("c", &table.card_id);

    // Written whole, the body would lose what they typed.
    let asked = r#"
GET {ws}/cards/{c} => 200 | read=/updatedAt
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{c}", "bodyMarkdown": "whole", "readAt": {read}}
  => 409 | because room_has_active_editors
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{c}", "appendMarkdown": "From the **agent**"} => 200
  | /bodyMarkdown with before | /bodyMarkdown with agent"#;
    steps.run(asked).await;
    while one.step(QUIET).await {}
    while two.step(QUIET).await {}
    let now = (one.epoch, two.epoch);
    assert_eq!(now, epochs, "nobody loads the document anew");
    assert!(one.editor.is_some() && two.editor.is_some(), "no docReset");
    one.send_update(&unsent).await;
    one.text("docAck").await;
    while two.step(QUIET).await {}
    assert_eq!(one.body(), two.body(), "the editors hold one document");
    let closed = th.app.collab().close(&th.app, &table.card_id).await;
    closed.expect("closed");
    let asked = r#"
agent: TOOL get_item {"workspaceId": "{workspace}", "kind": "card", "id": "{c}"} => 200
  | /item/bodyMarkdown with before | /item/bodyMarkdown with typed by one | /item/bodyMarkdown with agent"#;
    steps.run(asked).await;
    check_an_agents_version(&versions(&th.client, &table.card_id).await);

    // The fields first, then what is added; and never both bodies at once.
    let asked = r#"
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{c}", "title": "renamed", "appendMarkdown": "and more"}
  => 200 | /title is "renamed" | /bodyMarkdown with agent | /bodyMarkdown with and more
agent: POST /mcp {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "save_card", "arguments":
  {"workspaceId": "{workspace}", "cardId": "{c}", "bodyMarkdown": "a", "appendMarkdown": "b", "readAt": 1}}} => 200
  | /error/code is -32602"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_page_is_made_written_and_added_to_as_the_agents_and_commented_on() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    let page = r#""workspaceId": "{workspace}", "kind": "page", "containerId": "{wiki}""#;
    steps.name("in-wiki", steps.filled(page));
    let asked = r##"
agent: TOOL save_page_or_unit {{in-wiki}, "title": "Notes", "bodyMarkdown": "# Notes\n\nfirst"} => 200
  | /title is "Notes" | /bodyMarkdown with Notes | /bodyMarkdown with first | p=/id | made=/updatedAt
agent: TOOL save_page_or_unit {{in-wiki}, "id": "{p}", "appendMarkdown": "second"} => 200
  | /bodyMarkdown with first | /bodyMarkdown with second
GET {ws}/wikis/{wiki}/pages/{p}/body-versions => 200 | some {"cause": "agent", "agentTokenName": "agent"}
# Written whole as it was read: refused once it changed since.
agent: TOOL save_page_or_unit {{in-wiki}, "id": "{p}", "bodyMarkdown": "over", "readAt": {made}} => 409
# What is added to it takes none: it keeps what changed since. Nothing is added.
agent: POST /mcp {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "save_page_or_unit",
  "arguments": {{in-wiki}, "id": "{p}", "appendMarkdown": "late", "readAt": {made}}}} => 200 | /error/code is -32602
agent: TOOL get_item {{in-wiki}, "id": "{p}"} => 200 | /item/bodyMarkdown with second | /item/bodyMarkdown without late
agent: TOOL post_comment {{in-wiki}, "itemId": "{p}", "markdown": "Read it, **twice**."} => 200
  | /agentTokenName is "agent" | /markdown with twice | said=/id
agent: TOOL list_comments {{in-wiki}, "itemId": "{p}"} => 200 | /comments/0/id is "{said}"
GET {ws}/wikis/{wiki}/pages/{p}/comments => 200 | /0/fields/agentTokenName is "agent"
agent: TOOL post_comment {{in-wiki}, "itemId": "{p}", "markdown": "   "} => 400"##;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn progress_is_recorded_in_a_course_the_caller_joined_and_refused_in_one_they_did_not() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    let reader = agent_of(&th, &th.client, "read", &[TEST_WORKSPACE_ID]).await;
    steps.person("reader", &reader);
    // The other's course is open to them, and not joined: read, with no progress of theirs,
    // and none recorded.
    let asked = r#"
member: POST {ws}/courses {"visibility": "open", "title": "courses"} => 201 | theirs=/id
member: POST {ws}/courses/{theirs}/units {"kind": "unit", "title": "Theirs"} => 201 | their-unit=/id
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{course}",
  "title": "Week 1", "bodyMarkdown": "Read chapter one.", "progress": {"completed": true}} => 200
  | /bodyMarkdown with chapter one | /myProgress/completedAt number
reader: TOOL get_outline {"workspaceId": "{workspace}", "containerId": "{course}"} => 200
  | /kind is "course" | /units/0/updatedAt number | /myProgress len 1
reader: TOOL get_outline {"workspaceId": "{workspace}", "containerId": "{theirs}"} => 200 | /myProgress is []
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{theirs}",
  "id": "{their-unit}", "progress": {"completed": true}} => 403
reader: TOOL get_item {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{theirs}",
  "id": "{their-unit}"} => 200"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn what_a_tool_refuses_it_writes_nothing_of() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    let asked = r#"
# A page whose body names a file its wiki does not have is not made.
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "page", "containerId": "{wiki}",
  "title": "half", "bodyMarkdown": "[gone](attachments/{unknown})"} => 400
agent: TOOL get_outline {"workspaceId": "{workspace}", "containerId": "{wiki}"} => 200 | /pages is []
# A card made with what is added is made with it as its body; one that is there is
# not renamed when what it would add is refused.
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{board}", "title": "kept",
  "appendMarkdown": "made with it"} => 200 | /bodyMarkdown with made with it | made=/id
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{made}", "title": "renamed",
  "appendMarkdown": "   "} => 400
GET {ws}/cards/{made} => 200 | /title is "kept"
# A chapter has no body: one is not made with one. Nor is one with progress.
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{course}",
  "unitKind": "chapter", "title": "Part one", "bodyMarkdown": "x"} => 400
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{course}",
  "unitKind": "chapter", "title": "Part one", "appendMarkdown": "x"} => 400
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "unit", "containerId": "{course}",
  "unitKind": "chapter", "title": "Part two", "progress": {"completed": true}} => 400
agent: TOOL get_outline {"workspaceId": "{workspace}", "containerId": "{course}"} => 200 | /units is []"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn a_card_made_with_its_body_keeps_the_body_as_the_agents() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    for (member, body) in [
        ("bodyMarkdown", "Made **whole**."),
        ("appendMarkdown", "Made by adding."),
    ] {
        steps.name("member", member);
        steps.name("body", body);
        let asked = r#"
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{board}", "title": "new", "{member}": "{body}"} => 200
  | /bodyMarkdown with Made | made=/id"#;
        steps.run(asked).await;
        check_an_agents_version(&versions(&th.client, steps.named("made")).await);
    }
    th.teardown().await;
}

#[tokio::test]
async fn a_comment_that_names_nobody_or_someone_unseen_is_kept_and_read_without_their_name() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "talked of").await;
    // An account of another organization is somebody, whom the reader does not see.
    let (theirs, _, _) = crate::workspaces::another_organization(&th).await;
    let mut stranger = fvoci_model::User {
        id: fvoci_model::new_id(),
        username: "stranger.elsewhere".to_owned(),
        email: "stranger.elsewhere@sample.com".to_owned(),
        ..fvoci_model::User::default()
    };
    let stored = theirs.create_user(&mut stranger).await;
    stored.expect("their user is stored");

    let on_the_card = r#""workspaceId": "{workspace}", "kind": "card", "containerId": "{board}", "itemId": "{card}""#;
    steps.name("on-the-card", steps.filled(on_the_card));
    for (id, name) in [(UNKNOWN_ID, "ghost"), (&stranger.id, &stranger.username)] {
        steps.name("one", id);
        steps.name("name", name);
        let asked = r#"
agent: TOOL post_comment {{on-the-card}, "markdown": "ask @[{name}](fvoci-user://{one})"} => 200
  | /markdown with fvoci-user://{one} | without {name}"#;
        steps.run(asked).await;
    }
    let asked = r"
agent: TOOL list_comments {{on-the-card}} => 200 | /comments len 2 | without ghost | without stranger.elsewhere";
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn an_agent_makes_a_card_repeat_completes_cards_alike_and_reads_what_was_done() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    steps.name("chores", chores(&th.client).await);
    steps.name("weekly", weekly().to_string());
    // Completed alike, one of the two has a next card.
    let asked = r#"
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{chores}", "title": "water", "recurrence": {weekly},
  "properties": {"due": {"from": "2099-01-15"}}} => 200 | /recurrence is {weekly} | water=/id
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{chores}", "title": "sweep"} => 200 | sweep=/id
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{sweep}", "recurrence": null} => 200 | lacks recurrence
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{chores}", "cardIds": ["{water}", "{sweep}"],
  "properties": {"status": "done"}} => 200 | /cards len 2
GET {ws}/boards/{chores}/cards => 200 | len 3
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{chores}", "cardIds": [],
  "properties": {"status": "done"}} => 400
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{water}", "perPage": 1} => 200 | /lines len 1
  | /lines/0 has {"kind": "property", "after": "done", "actorTokenName": "agent"}
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{water}", "page": 2, "perPage": 1} => 200
  | /lines/0/kind is "created""#;
    steps.run(asked).await;
    th.teardown().await;
}

/// More cards than a batch takes are refused, and nothing of them is written; the
/// activity of a card the agent's person may not read, or of another workspace, is
/// not found, as that of no card is.
#[tokio::test]
async fn too_many_cards_and_a_card_out_of_reach_are_refused_to_an_agent() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "a card").await;
    steps.name("chores", chores(&th.client).await);
    steps.name("theirs", chores(&th.client2).await);
    let ids: Vec<String> = (0..201).map(|_| fvoci_model::new_id()).collect();
    steps.name("ids", json!(ids).to_string());
    let asked = r#"
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{chores}", "cardIds": {ids},
  "properties": {"status": "done"}} => 400
member: POST {ws}/boards/{theirs}/cards {"title": "theirs"} => 201 | private=/id
POST {root}/boards {"visibility": "open", "title": "root"} => 201 | elsewhere=/id
POST {root}/boards/{elsewhere}/cards {"title": "theirs"} => 201 | of-root=/id
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{unknown}"} => 404 | detail=/detail
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{private}"} => 404 | /detail is "{detail}"
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{of-root}"} => 404 | /detail is "{detail}""#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A time an agent sends is a number like any other: at either end of `i64`, past the
/// last time a JavaScript `Date` holds or before the epoch, `updatedSince` of a listing
/// and `readAt` of a card's or a page's write are answered or refused as the tool's own
/// outcome, never as a failure of the server.
#[tokio::test]
async fn times_at_and_past_the_ends_are_the_tools_outcome_and_no_failure() {
    let th = Setup::native().start().await.init_basic().await;
    let steps = with_an_agent(&th, &th.client, "dated").await;
    for value in [i64::MAX, i64::MIN, fvoci_model::MAX_TIME_MILLIS + 1, -1] {
        let of_board = r#"{"workspaceId": "{workspace}", "boardId": "{board}"}"#;
        let mut listing = steps.json(of_board);
        listing["updatedSince"] = json!(value);
        let written =
            r#"{"workspaceId": "{workspace}", "cardId": "{card}", "bodyMarkdown": "whole"}"#;
        let mut write = steps.json(written);
        write["readAt"] = json!(value);
        for (tool, arguments) in [("list_cards", listing), ("save_card", write)] {
            let result = call(steps.client("agent"), tool, &arguments).await;
            assert_not_internal_error(&result, tool, value);
        }
    }
    th.teardown().await;
}

/// Rejects MCP tool error payloads that hide an HTTP 5xx / internal-error problem.
#[track_caller]
fn assert_not_internal_error(result: &Value, tool: &str, value: i64) {
    assert!(result["isError"].is_boolean(), "{tool} {value}: {result}");
    if result["isError"] == true {
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        let problem: Value = serde_json::from_str(text)
            .unwrap_or_else(|_| panic!("{tool} {value}: error text is not JSON: {result}"));
        let status = problem["status"].as_u64().unwrap_or(500);
        assert!(status < 500, "{tool} {value}: failed: {problem}");
        let kind = &problem["type"];
        assert_ne!(
            kind, "/problems/internal-error",
            "{tool} {value}: {problem}"
        );
    }
}

/// U+0000, which PostgreSQL keeps in no text, in what an agent sends: a tool that writes
/// refuses it as the routes do (400, naming what holds it), and one that reads finds
/// nothing by it; none fails the server.
#[tokio::test]
async fn u0000_is_refused_by_a_tool_that_writes_and_finds_nothing_for_one_that_reads() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "plain").await;
    steps.name("nul", r"a\u0000b");
    let asked = r#"
agent: TOOL find_people {"workspaceId": "{workspace}", "q": "{nul}"} => 200 | /people is []
agent: TOOL search_workspace {"workspaceId": "{workspace}", "q": "{nul}"} => 200 | /hits is []
agent: TOOL list_cards {"workspaceId": "{workspace}", "boardId": "{board}", "q": "{nul}"} => 200 | /cards is []
agent: TOOL list_cards {"workspaceId": "{workspace}", "boardId": "{board}", "propertyId": "{nul}",
  "propertyValue": "{nul}", "assigneeId": "{nul}"} => 200 | /cards is []
agent: TOOL list_cards {"workspaceId": "{workspace}", "boardId": "{nul}"} => 404
agent: TOOL list_comments {"workspaceId": "{workspace}", "kind": "card", "containerId": "{board}",
  "itemId": "{nul}"} => 404
agent: TOOL get_workspace_overview {"workspaceId": "{nul}"} => 404
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{board}", "title": "{nul}"} => 400 | at /title
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{card}", "appendMarkdown": "{nul}"} => 400
  | at /markdown
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{card}", "bodyMarkdown": "{nul}"} => 400
  | at /bodyMarkdown
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{card}", "properties": {"{nul}": "{nul}"}} => 400
  | at /updatedProperties
agent: TOOL post_comment {"workspaceId": "{workspace}", "kind": "card", "containerId": "{board}",
  "itemId": "{card}", "markdown": "{nul}"} => 400 | at /markdown
GET {ws}/boards/{board}/cards => 200 | /*/title is ["plain"]"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// What a write token lets an agent write is what its person may write: a viewer of a
/// board and a wiki, through every tool that writes, makes and changes nothing there;
/// a commenter comments and changes nothing else.
#[tokio::test]
async fn a_write_token_writes_no_more_than_its_persons_role_on_the_board() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client2, "kept").await;
    steps.identify("member").await;
    let asked = r#"
POST {ws}/wikis/{wiki}/pages {"title": "Secret"} => 201 | page=/id
POST {ws}/containers/{board}/members {"userId": "{member}", "role": "viewer"} => 200
POST {ws}/containers/{wiki}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    for (role, commented) in [("viewer", "403"), ("commenter", "200")] {
        steps.name("role", role);
        let asked = r#"
PUT {ws}/containers/{board}/members/{member} {"role": "{role}"} => 200
PUT {ws}/containers/{wiki}/members/{member} {"role": "{role}"} => 200
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{board}", "title": "made"} => 403
agent: TOOL save_card {"workspaceId": "{workspace}", "boardId": "{board}", "bodyMarkdown": "made"} => 403
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{card}", "title": "changed"} => 403
agent: TOOL save_card {"workspaceId": "{workspace}", "cardId": "{card}", "appendMarkdown": "added"} => 403
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{board}", "cardIds": ["{card}"],
  "properties": {"p": "v"}} => 403
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "page", "containerId": "{wiki}",
  "title": "made"} => 403
agent: TOOL save_page_or_unit {"workspaceId": "{workspace}", "kind": "page", "containerId": "{wiki}",
  "id": "{page}", "title": "changed"} => 403"#;
        steps.run(asked).await;
        let comment = r#"agent: TOOL post_comment {"workspaceId": "{workspace}", "kind": "card",
  "containerId": "{board}", "itemId": "{card}", "markdown": "said"}"#;
        steps.run(&format!("{comment} => {commented}")).await;
    }
    let asked = r#"
GET {ws}/boards/{board}/cards => 200 | len 1 | /0 has {"title": "kept", "properties": {}}
GET {ws}/wikis/{wiki}/pages => 200 | without made | without changed | some {"id": "{page}"}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// The bounds an agent is told of its arguments are kept, not only told: one past each,
/// and none where one is needed, is refused at the argument, by the same reading of it
/// as the routes', and nothing is written.
#[tokio::test]
async fn an_argument_past_its_bound_is_refused_where_it_is() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = with_an_agent(&th, &th.client, "kept").await;
    steps.name(
        "too-many",
        json!(vec![steps.named("card"); 201]).to_string(),
    );
    let mut every_366 = weekly();
    every_366["every"] = json!(366);
    steps.name("every-366", every_366.to_string());
    // A repetition is read as its arguments are: past 365 it is no argument of the tool.
    let asked = r#"
agent: TOOL search_workspace {"workspaceId": "{workspace}", "q": "kept", "limit": 51} => 400 | at parameter limit
agent: TOOL search_workspace {"workspaceId": "{workspace}", "q": "kept", "limit": 0} => 400 | at parameter limit
agent: TOOL list_cards {"workspaceId": "{workspace}", "boardId": "{board}", "perPage": 1001} => 400
  | at parameter perPage
agent: TOOL list_activity {"workspaceId": "{workspace}", "cardId": "{card}", "perPage": 1001} => 400
  | at parameter perPage
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{board}", "cardIds": {too-many},
  "properties": {}} => 400 | at /cardIds
agent: TOOL save_cards {"workspaceId": "{workspace}", "boardId": "{board}", "cardIds": [], "properties": {}} => 400
  | at /cardIds
agent: POST /mcp {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "save_card", "arguments":
  {"workspaceId": "{workspace}", "cardId": "{card}", "recurrence": {every-366}}}} => 200
  | /error/code is -32602 | /error/message with 1 to 365
GET {ws}/cards/{card} => 200 | has {"title": "kept"} | lacks recurrence"#;
    steps.run(asked).await;
    th.teardown().await;
}

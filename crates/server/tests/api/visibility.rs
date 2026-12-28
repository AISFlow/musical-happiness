//! What a user cannot see answers as what does not exist.
//!
//! For every route that names a board, a block, a card, a file, a category or a
//! subscription, a user who has no business with it gets the same answer as for an
//! identifier nobody has: the same status, the same code, the same message. Nothing in
//! an answer tells the two apart, so nothing is learned about what others have.
//!
//! "An identifier nobody has" is asked twice: with a well-formed identifier that names
//! nothing, and with text that is no identifier at all. What cannot be an identifier is
//! not there either, and it gets the same answer again.
//!
//! The requests are tables of text, one to a line, in the words of [`Steps`].

use fvoci_model::{BlockType, new_id};
use reqwest::StatusCode;
use serde_json::Value;

use crate::blocks::{blocks_of, child_of, insert_one, new_block};
use crate::common::{ApiResponse, Setup, TestServer};
use crate::steps::Steps;

/// The requests of a table: its lines, without its comments.
fn requests(table: &str) -> impl Iterator<Item = &str> {
    let lines = table.lines().map(str::trim);
    lines.filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// What exists and is hidden from the second user, and what stands in for it in the
/// request that names nothing: `{board}`, `{card}`, `{trashed}` (a card of the board in its
/// trash), `{file}`, `{category}` and `{owner}`. The second user, `{outsider}`, sees none
/// of it, and has a private board (`{own-board}`) with a card (`{own-card}`) and a block
/// below it, and a category (`{own-category}`).
struct Hidden {
    th: TestServer,
    /// Where the names are what the first user has.
    there: Steps,
    /// Where they are identifiers nobody has.
    missing: Steps,
    /// Where they are text that is no identifier.
    malformed: Steps,
}

/// A card with an attachment on a new private board of `who`, and a category named `name`
/// next to the default one, which the entry makes; answers the board, the card and the
/// category.
async fn things_of(steps: &mut Steps, who: &str, name: &str) -> [String; 3] {
    steps.name("name", name);
    steps.name("who", steps.client(who).me().await.id);
    let made = |step: &str| {
        if who.is_empty() {
            step.to_owned()
        } else {
            format!("{who}: {step}")
        }
    };
    let board = made(r#"POST {ws}/boards {"visibility": "private"} => 201 | board=/id"#);
    steps.run(&board).await;
    let client = steps.client(who);
    let card = insert_one(
        client,
        &new_block(steps.named("board"), BlockType::Card, ""),
    )
    .await;
    insert_one(client, &child_of(&card, BlockType::Attachment, "")).await;
    steps.run(&made("GET {ws}/entry => 200")).await;
    let category = r#"POST {ws}/categories {"name": "{name}", "userId": "{who}", "workspaceId": "{workspace}"}"#;
    steps
        .run(&made(&format!("{category} => 201 | category=/id")))
        .await;
    [
        steps.named("board").to_owned(),
        card.id,
        steps.named("category").to_owned(),
    ]
}

impl Hidden {
    async fn start() -> Self {
        let th = Setup::local_mode().start().await.init_basic().await;
        let mut there = Steps::of(&th);
        there.name("owner", th.client.me().await.id);
        there.name("outsider", th.client2.me().await.id);
        let [board, card, category] = things_of(&mut there, "", "Hidden").await;
        let own = things_of(&mut there, "member", "Own").await;
        let trashed = insert_one(&th.client, &new_block(&board, BlockType::Card, "")).await;
        let file = crate::files::upload(&th.client, &board, "hidden.txt", b"hidden").await;
        file.check_created();
        let file = crate::files::uploaded_id(&file);
        for (name, own) in ["own-board", "own-card", "own-category"]
            .into_iter()
            .zip(own)
        {
            there.name(name, own);
        }
        let (mut missing, mut malformed) = (there.clone(), there.clone());
        let no_file = format!("{}.txt", fvoci_server::auth::secret::new_secret());
        let owner = there.named("owner").to_owned();
        for (name, id, nobodys, text) in [
            ("board", board, new_id(), "no-board"),
            ("card", card, new_id(), "no-card"),
            ("trashed", trashed.id, new_id(), "no-card"),
            ("file", file, no_file, "no-file.txt"),
            ("category", category, new_id(), "no-category"),
            ("owner", owner, new_id(), "no-user"),
        ] {
            there.name(name, id);
            missing.name(name, nobodys);
            malformed.name(name, text);
        }
        let asked = r#"
POST {ws}/boards/{board}/cards/batch-delete {"cardIds": ["{trashed}"]} => 204
POST {ws}/subscriptions {"blockType": "card", "blockId": "{card}", "userId": "{owner}"} => 201
POST {ws}/containers/{board}/public-link {"enabled": true} => 200"#;
        there.run(asked).await;
        Self {
            th,
            there,
            missing,
            malformed,
        }
    }

    /// What `who` is told of what is there, of what is not, and of text that is no
    /// identifier.
    async fn answers(&self, who: &str, request: &str) -> [ApiResponse; 3] {
        let request = format!("{who}: {request}");
        [
            self.there.ask(&request).await,
            self.missing.ask(&request).await,
            self.malformed.ask(&request).await,
        ]
    }
}

/// Every route that names something of the hidden owner's.
const CASES: &str = r#"
# The board itself.
GET {ws}/containers/{board}
PATCH {ws}/containers/{board} {"title": "by an outsider"}
PUT {ws}/boards/{board}/property-order []
DELETE {ws}/containers/{board}
POST {ws}/containers/{board}/duplicate
POST {ws}/containers/{board}/restore
GET {ws}/containers/{board}/archive/export
GET {ws}/containers/{board}/markdown/export
# Its members.
GET {ws}/containers/{board}/members
POST {ws}/containers/{board}/members {"userId": "somebody", "role": "editor"}
PUT {ws}/containers/{board}/members/{owner} {"userId": "somebody", "role": "editor"}
DELETE {ws}/containers/{board}/members/{owner}
POST {ws}/containers/{board}/join
POST {ws}/containers/{board}/leave
# Its sharing.
GET {ws}/containers/{board}/public-link
POST {ws}/containers/{board}/public-link {"enabled": false}
# Its automations: the rules, one of them (a card stands for a rule nobody sees), a dry run.
GET {ws}/boards/{board}/automations
POST {ws}/boards/{board}/automations {"name": "x", "trigger": {"type": "commentAdded"}, "actions": [{"type": "addComment", "text": "x"}]}
POST {ws}/boards/{board}/automations/dry-run {"cardId": "{card}"}
PATCH {ws}/boards/{board}/automations/{card} {"name": "x"}
POST {ws}/boards/{board}/automations/{card}/disable
GET {ws}/boards/{board}/automations/{card}/runs
# Its views, the comments of its card, and its cards in batches.
POST {ws}/boards/{board}/views {"title": "x", "viewType": "board"}
GET {ws}/boards/{board}/cards/{card}/comments
POST {ws}/boards/{board}/cards/{card}/comments {"body": {"type": "doc", "content": [{"type": "paragraph"}]}}
# A reaction to its card, added and taken off.
PUT {ws}/containers/{board}/blocks/{card}/reactions/%F0%9F%91%8D
DELETE {ws}/containers/{board}/blocks/{card}/reactions/%F0%9F%91%8D
GET {ws}/boards/{board}/cards/{card}/comments/{card}/versions
POST {ws}/boards/{board}/cards/batch-delete {"cardIds": ["{card}"]}
POST {ws}/boards/{board}/cards/batch-restore {"cardIds": ["{card}"]}
POST {ws}/boards/{board}/cards/{card}/duplicate
GET {ws}/boards/{board}/trash/cards
# Its cards, by the board and by themselves.
GET {ws}/boards/{board}/cards
POST {ws}/boards/{board}/cards {"title": "by an outsider"}
GET {ws}/cards/{card}
PATCH {ws}/cards/{card} {"title": "by an outsider"}
GET {ws}/cards/{card}/activity
# Its files.
GET {ws}/containers/{board}/files/{file}
GET {ws}/containers/{board}/files/{file}/info
# A subscription to one of its blocks, and the owner's subscriptions.
POST {ws}/subscriptions {"blockType": "card", "blockId": "{card}", "userId": "{outsider}"}
GET {ws}/subscriptions/{owner}
DELETE {ws}/subscriptions/{card}/{owner}
# A star put on the board and on its card, and taken off them: the outsider has none there
# to take off, and is told so (404) as of an identifier of nothing, whatever the identifier
# names (`favorites.rs`).
PUT {ws}/favorites/{board}
PUT {ws}/favorites/{card}
DELETE {ws}/favorites/{board}
DELETE {ws}/favorites/{card}
# Markdown added to its card's body, asked before the request is read: one that is no
# request (no `markdown`) is not there either.
POST {ws}/cards/{card}/body/markdown {}
# The owner's category.
PATCH {ws}/categories/{category} {"name": "x"}
DELETE {ws}/categories/{category}
PUT {ws}/categories/{category}/container-order []
PUT {ws}/categories/{category}/containers/{board} {}
PUT {ws}/categories/{category}/containers/{board} {"hidden": true}
# The views of the board, the attachments of its card and a batch of its cards; the card
# stands in for a view and an attachment.
GET {ws}/boards/{board}/views
GET {ws}/boards/{board}/views/{card}
PATCH {ws}/boards/{board}/views/{card} {"title": "by an outsider"}
DELETE {ws}/boards/{board}/views/{card}
POST {ws}/boards/{board}/views/{card}/restore
POST {ws}/boards/{board}/views/{card}/move {"after": ""}
POST {ws}/boards/{board}/views/{card}/duplicate {}
# Its card moved in a view of it.
POST {ws}/boards/{board}/views/{card}/card-moves {"cardIds": ["{card}"]}
GET {ws}/boards/{board}/cards/{card}/attachments
DELETE {ws}/boards/{board}/cards/{card}/attachments/{card}
POST {ws}/boards/{board}/cards/{card}/attachments/{card}/restore
POST {ws}/boards/{board}/cards/batch-patch {"cardIds": ["{card}"], "updatedProperties": {"note": "x"}}
"#;

/// Requests that name something of the asker's own together with something hidden: the
/// places where one part of a request passes every check and the other part must not
/// be given away by the answer.
const MIXED_CASES: &str = r#"
# A hidden card through the asker's own board, alone and with the asker's own.
GET {ws}/boards/{own-board}/views/{card}
GET {ws}/boards/{own-board}/cards/{card}/comments
POST {ws}/boards/{own-board}/cards/{card}/duplicate
PUT {ws}/containers/{own-board}/blocks/{card}/reactions/%F0%9F%91%8D
# A hidden card tried by the rules of the asker's own board.
POST {ws}/boards/{own-board}/automations/dry-run {"cardId": "{card}"}
POST {ws}/boards/{own-board}/cards/batch-patch {"cardIds": ["{own-card}", "{card}"], "updatedProperties": {}}
POST {ws}/boards/{own-board}/cards/batch-delete {"cardIds": ["{own-card}", "{card}"]}
POST {ws}/boards/{own-board}/cards/batch-restore {"cardIds": ["{card}"]}
# A card in the trash of a hidden board, through the asker's own board.
POST {ws}/boards/{own-board}/cards/batch-restore {"cardIds": ["{trashed}"]}
# A file of a hidden board attached to the asker's own card.
POST {ws}/boards/{own-board}/cards/{own-card}/attachments {"fileId": "{file}", "title": "x"}
# A hidden board in the asker's own category.
PUT {ws}/categories/{own-category}/containers/{board} {}
PUT {ws}/categories/{own-category}/containers/{board} {"hidden": true}
PUT {ws}/categories/{own-category}/containers/{board} {"hidden": false}
# A new category that names the identifier of somebody's category.
POST {ws}/categories {"id": "{category}", "name": "x", "userId": "{outsider}", "workspaceId": "{workspace}"}
# A file of the hidden board through the asker's own board.
GET {ws}/containers/{own-board}/files/{file}
GET {ws}/containers/{own-board}/files/{file}/info
# A hidden card named as a view, as an attachment and as a card of a batch.
PATCH {ws}/boards/{own-board}/views/{card} {"title": "by an outsider"}
DELETE {ws}/boards/{own-board}/views/{card}
POST {ws}/boards/{own-board}/views/{card}/restore
GET {ws}/boards/{own-board}/cards/{card}/attachments
DELETE {ws}/boards/{own-board}/cards/{own-card}/attachments/{card}
POST {ws}/boards/{own-board}/cards/{own-card}/attachments/{card}/restore
POST {ws}/boards/{own-board}/cards/batch-patch {"cardIds": ["{own-card}", "{card}"], "updatedProperties": {"note": "x"}}
"#;

/// Whether the route reads the identifiers of its body as identifiers before it looks
/// for anything: a card batch to the trash or back, which refuses text that is no
/// identifier by what it is (400 at the member), whatever is stored.
fn reads_identifiers_first(request: &str) -> bool {
    request.contains("/cards/batch-delete ") || request.contains("/cards/batch-restore ")
}

/// Whether a route read the identifier and found nothing (else any two answers compare alike):
/// its own 404, not the router's, or removing no member, adding none or listing by nothing.
fn read_and_found_nothing(request: &str, answer: &ApiResponse) -> bool {
    let member = request.contains("/containers/") && request.contains("/members");
    let nothing = match request.split_once(' ').expect("a method") {
        ("DELETE", _) if member => StatusCode::NO_CONTENT,
        ("POST", _) if member => StatusCode::BAD_REQUEST,
        ("GET", path) if path.starts_with("/users/me/time/entries?") => StatusCode::OK,
        _ => StatusCode::NOT_FOUND,
    };
    answer.status == nothing && told(answer).1["detail"] != "route not found"
}

/// The parts of an answer a client could tell two requests apart by: its status, and its
/// body, which is JSON where there is one.
#[track_caller]
fn told(answer: &ApiResponse) -> (StatusCode, Value) {
    if !answer.body.is_empty() {
        answer.value();
    }
    answer.problem()
}

#[tokio::test]
async fn what_a_user_cannot_see_answers_as_what_does_not_exist() {
    let mut hidden = Box::pin(Hidden::start()).await;
    for case in requests(CASES) {
        let [there, missing, malformed] = hidden.answers("member", case).await;
        assert_eq!(there.status, StatusCode::NOT_FOUND, "{case}: hidden");
        there.check_not_found();
        assert_eq!(told(&there), told(&missing), "{case}: hidden and missing");
        assert_eq!(
            told(&missing),
            told(&malformed),
            "{case}: missing and no identifier"
        );
        assert_eq!(there.value()["type"], "/problems/not-found", "{case}");
    }
    // None of it changed anything: the owner still has it all, is alone on the board, and
    // has their subscription.
    let asked = r"
GET {ws}/containers/{board} => 200
GET {ws}/containers/{board}/members => 200 | len 1
GET {ws}/subscriptions/{owner} => 200 | len 1";
    hidden.there.run(asked).await;
    let blocks = blocks_of(&hidden.th.client, hidden.there.named("board")).await;
    assert_eq!(blocks.len(), 2, "the card and its text");
    hidden.th.teardown().await;
}

/// The same where a request names something of the asker's own next to something
/// hidden: the request is refused, and the same way as for an identifier nobody has.
#[tokio::test]
async fn a_hidden_thing_next_to_an_own_one_answers_as_one_that_does_not_exist() {
    let hidden = Box::pin(Hidden::start()).await;
    let outsider = &hidden.th.client2;
    let own_board = hidden.there.named("own-board");
    let before = blocks_of(outsider, own_board).await;
    for case in requests(MIXED_CASES) {
        let [there, missing, malformed] = hidden.answers("member", case).await;
        assert!(there.status.is_client_error(), "{case}: {}", there.text());
        assert_eq!(told(&there), told(&missing), "{case}: hidden and missing");
        if reads_identifiers_first(case) {
            let status = malformed.status;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{case}: no identifier");
            malformed.check_bad_request();
            let place = malformed.refused_at();
            assert!(
                place.starts_with("/cardIds/"),
                "{case}: refused for what it is"
            );
            continue;
        }
        assert_eq!(
            told(&missing),
            told(&malformed),
            "{case}: missing and no identifier"
        );
    }
    // The outsider's own things are as they were, and so are the owner's: a card and its
    // attachment.
    let own = blocks_of(outsider, own_board).await;
    assert_eq!(own.len(), 2, "nothing added");
    assert_eq!(own, before, "and nothing patched");
    let blocks = blocks_of(&hidden.th.client, hidden.there.named("board")).await;
    assert_eq!(blocks.len(), 2);
    hidden.th.teardown().await;
}

/// Without a session the answer is the same for everything too: 401, whatever is named.
#[tokio::test]
async fn without_a_session_nothing_is_told_either() {
    let hidden = Box::pin(Hidden::start()).await;
    for case in requests(CASES) {
        let [there, missing, _] = hidden.answers("nobody", case).await;
        assert_eq!(there.status, StatusCode::UNAUTHORIZED, "{case}: there");
        there.check_unauthorized();
        assert_eq!(told(&there), told(&missing), "{case}: there and missing");
    }
    hidden.th.teardown().await;
}

/// The routes of one webhook endpoint of the organization `{org}` and of one of its
/// deliveries: `{}` stands for the endpoint.
const OF_A_WEBHOOK: &str = r#"
PATCH /org/{org}/webhooks/{} {"description": "x"}
DELETE /org/{org}/webhooks/{}
POST /org/{org}/webhooks/{}/rotate-secret
POST /org/{org}/webhooks/{}/test
GET /org/{org}/webhooks/{}/deliveries
POST /org/{org}/webhooks/{}/deliveries/{unknown}/redeliver
"#;

/// A webhook endpoint answers to the administrators of its organization alone: to a
/// member who does not administer it, and to the administrator of another
/// organization, it is as one that is not there; and a delivery of an endpoint is
/// asked for under its own endpoint alone.
#[tokio::test]
async fn a_webhook_endpoint_is_its_organizations_administrators_alone() {
    let setup = Setup::local_mode().configure(crate::webhook_sink::with_webhooks);
    let th = setup.start().await.init_basic().await;
    let org = crate::oidc::org_of(&th).await;
    let sink = crate::webhook_sink::WebhookSink::start().await;
    let mut steps = Steps::of(&th);
    for name in ["endpoint", "other"] {
        let events = ["card.created"];
        let made = crate::webhook_sink::register(&th.client, &org, &sink.url, &events, None).await;
        steps.name(name, made.0);
    }
    let (theirs, _, _) = crate::workspaces::another_organization(&th).await;
    steps.name("theirs", theirs.tenant().org_id().expect("an organization"));
    steps.name("nowhere", new_id());
    steps.name("nothing", new_id());
    // `who` is told the same of an endpoint of `org` as of one of `nowhere`.
    let alike = async |steps: &mut Steps,
                       who: &str,
                       [org, endpoint]: [&str; 2],
                       [nowhere, nothing]: [&str; 2]| {
        for request in requests(OF_A_WEBHOOK) {
            let asked = |org: &str, endpoint: &str| {
                let request = request.replace("{org}", &format!("{{{org}}}"));
                format!(
                    "{who}: {}",
                    request.replace("{}", &format!("{{{endpoint}}}"))
                )
            };
            let answer = steps.ask(&asked(org, endpoint)).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{request}: {who}");
            answer.check_not_found();
            let of_nothing = steps.ask(&asked(nowhere, nothing)).await;
            assert_eq!(answer.problem(), of_nothing.problem(), "{request}");
        }
    };
    steps.name("org", org);

    // The member who does not administer the organization is told what they are told
    // of an organization that is not there.
    for endpoint in ["endpoint", "nothing"] {
        alike(
            &mut steps,
            "member",
            ["org", endpoint],
            ["nowhere", endpoint],
        )
        .await;
    }
    // The administrator, who asks for a delivery under another of the organization's
    // endpoints.
    let asked = r"
member: GET /org/{org}/webhooks => 404
POST /org/{org}/webhooks/{endpoint}/test => 202 | event=/id
POST /org/{org}/webhooks/{other}/deliveries/{event}/redeliver => 404
POST /org/{org}/webhooks/{endpoint}/deliveries/{event}/redeliver => 204";
    steps.run(asked).await;
    // Every route of an endpoint of one organization asked under another, which the
    // administrator administers too, tells what it tells of an endpoint that is not there.
    let me = th.client.me().await.id;
    let too = theirs
        .add_organization_member(&me, fvoci_model::OrgRole::Admin)
        .await;
    too.expect("the administrator administers the other organization too");
    steps.run("GET /org/{theirs}/webhooks => 200").await;
    alike(
        &mut steps,
        "",
        ["theirs", "endpoint"],
        ["theirs", "nothing"],
    )
    .await;
    th.teardown().await;
}

/// The routes that name something, asked by an administrator of the organization and of the
/// instance on their own board, in their own workspace and about themselves; `{}` stands
/// for the identifier that is asked about.
const ANYTHING: &str = r#"
GET /w/{}
GET /w/{}/boards
GET /w/{}/templates
GET /w/{}/users
GET /w/{}/entry
GET /w/{}/boards/search?q=x
POST /w/{}/onboard
GET {ws}/users/{}
GET {ws}/subscriptions/{}
DELETE {ws}/subscriptions/{}/{owner}
DELETE {ws}/subscriptions/{card}/{}
GET {ws}/cards/{}
PATCH {ws}/cards/{} {"title": "x"}
GET {ws}/boards/{board}/views/{}
PATCH {ws}/boards/{board}/views/{} {"title": "x"}
DELETE {ws}/boards/{board}/views/{}
POST {ws}/boards/{board}/views/{}/restore
POST {ws}/boards/{board}/cards/{}/duplicate
GET {ws}/boards/{board}/cards/{}/comments
DELETE {ws}/boards/{board}/cards/{card}/comments/{}
GET {ws}/boards/{board}/cards/{card}/comments/{}/versions
PUT {ws}/containers/{board}/members/{} {"role": "editor"}
DELETE {ws}/containers/{board}/members/{}
POST {ws}/containers/{board}/members {"userId": "{}", "role": "editor"}
POST {ws}/containers/{board}/duplicate?toWorkspace={}
PATCH {ws}/categories/{} {"name": "x"}
DELETE {ws}/categories/{}
PUT {ws}/categories/{}/containers/{board} {"index": 0}
PUT {ws}/categories/{category}/containers/{} {"index": 0}
PUT {ws}/categories/{category}/containers/{} {"hidden": true}
POST {ws}/subscriptions {"blockType": "card", "blockId": "{}", "userId": "{owner}"}
# Who is in a workspace, and the links that let others in.
POST /w/{}/invitations
GET /w/{}/invitations
GET /w/{}/members
PUT /w/{}/members/{owner} {"role": "member"}
DELETE /w/{}/members/{owner}
DELETE /w/{}/invitations/{unknown}
PUT /w/{}/guest-invitations {"enabled": true}
# The organization and a workspace's audit log.
GET /w/{}/audit
GET /org/{}
GET /org/{}/workspaces
PATCH /org/{org}/workspaces/{} {"name": "x"}
DELETE /org/{org}/workspaces/{}
POST /org/{org}/workspaces/{}/restore
POST /org/{org}/workspaces/{}/join
POST /org/{org}/workspaces/{}/leave
PUT /org/{org}/members/{}/role {"role": "admin"}
GET /org/{}/webhooks
# The asker's own time.
PATCH /users/me/time/entries/{} {"note": "x"}
DELETE /users/me/time/entries/{}
GET /users/me/time/entries?blockId={}
GET /users/me/time/entries?containerId={}
POST /users/me/time/start {"workspaceId": "{}", "kind": "work"}
POST /users/me/time/start {"containerId": "{}", "kind": "work"}
POST /users/me/time/start {"blockId": "{}", "kind": "work"}
POST /users/me/time/entries {"workspaceId": "{}", "kind": "study", "startedAt": 1, "endedAt": 2}
POST /users/me/time/entries {"blockId": "{}", "kind": "study", "startedAt": 1, "endedAt": 2}
# The suppression list of outgoing mail, whose entries no organization has.
POST /operator/mail-suppressions/{}/lift {"reason": "visibility"}
# What a board tells of one of its cards by the card's identifier.
GET {ws}/boards/{board}/cards/{}/form-consent
"#;

/// Text that is no identifier answers as an identifier of nothing, also where the asker
/// is allowed everything: on their own board, in their own workspace, about themselves. An
/// identifier column takes no such text, and no route may let that show: not as a 500,
/// and not as an answer that differs from "there is no such thing".
#[tokio::test]
async fn text_that_is_no_identifier_answers_as_an_identifier_of_nothing() {
    let Hidden {
        th,
        there: mut steps,
        ..
    } = Box::pin(Hidden::start()).await;
    let workspaces: Value = th.client.get("/users/me/workspaces").await.ok_json();
    // The owner administers the organization.
    steps.name(
        "org",
        workspaces[0]["orgId"].as_str().expect("an organization"),
    );
    // Stepped up, as the operator's routes ask before they read what they name.
    steps.confirm_password(&th, "").await;
    let unknown = new_id();
    for request in requests(ANYTHING).chain(requests(OF_A_WEBHOOK)) {
        let mut asked = steps.clone();
        let request = &request.replace("{}", "{asked}");
        let mut ask = async |identifier: &str| {
            asked.name("asked", identifier);
            asked.ask(request).await
        };
        let missing = ask(&unknown).await;
        let read = read_and_found_nothing(request, &missing);
        assert!(read, "{request}: {:?}", told(&missing));
        // (An empty value is not in the list: an empty path segment is another route,
        // and an empty member of a body is a missing one.)
        for no_identifier in [
            "nope",
            "0",
            "01890A5D-AC96-774B-BCCE-B302099A8057",
            "00000000-0000-0000-0000-000000000000",
            "' OR 1=1 --",
        ] {
            let malformed = ask(no_identifier).await;
            let what = "what is no identifier answers as an identifier of nothing";
            assert_eq!(
                told(&missing),
                told(&malformed),
                "{request} {no_identifier:?}: {what}"
            );
        }
    }
    th.teardown().await;
}

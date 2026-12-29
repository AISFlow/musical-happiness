//! A board's or a wiki's site (`/s/{slug}`): its settings for the container's admins,
//! what anybody reads and finds of it without a session, the head of its page, the
//! organization's kill switch, its search as a search of the database, and its copy into
//! another organization, which holds nothing of the people it came from.

use std::time::Duration;

use reqwest::{Method, StatusCode};
use serde_json::Value;

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{upload_in, uploaded_id};
use crate::own_space::own_workspace;
use crate::references::made;
use crate::steps::Steps;

/// A server where an account starts organizations of its own: a reader's elsewhere.
fn open(config: &mut fvoci_server::config::Configuration) {
    "open".clone_into(&mut config.org_creation);
}

/// The steps on a server, and in the workspace of its tests a container of each kind made
/// by the first user: `board` with `card` and `wiki` with `page`. Each has its settings of a
/// site at `of-board` and `of-wiki`. The first user is `me`, with their `username` and
/// `email`.
async fn with_containers(ts: &TestServer, visibility: &str, title: &str) -> Steps {
    let mut steps = Steps::of(ts);
    let made = made(&ts.client, TEST_WS, visibility, title).await;
    let me = ts.client.me().await;
    let email = ts.email_of(&me.username).await;
    for (name, value) in [
        ("board", &made.board),
        ("card", &made.card),
        ("wiki", &made.wiki),
        ("page", &made.page),
        ("me", &me.id),
        ("username", &me.username),
        ("email", &email),
    ] {
        steps.name(name, value);
    }
    for kind in ["board", "wiki"] {
        let settings = format!("{TEST_WS}/containers/{}/public-site", steps.named(kind));
        steps.name(&format!("of-{kind}"), settings);
    }
    steps
}

/// An organization of the second user's, which its workspace `theirs` is of, to copy into.
async fn a_readers_organization(steps: &mut Steps) {
    let made = r#"member: POST /org {"name": "Readers"} => 201 | theirs=/id"#;
    steps.run(made).await;
}

/// The page `/s/...` of the server, as a browser asks for it: status, `X-Robots-Tag`,
/// and the HTML.
async fn page_of(th: &TestServer, path: &str) -> (StatusCode, String, String) {
    let answer = Client::send(th.anonymous().raw_request(Method::GET, path)).await;
    (answer.status, answer.header("x-robots-tag"), answer.text())
}

/// The page of the wiki, whose body mentions the first user, as they write it.
async fn mention_in(steps: &mut Steps) {
    let asked = r#"
GET {ws}/wikis/{wiki}/pages/{page} => 200 | read=/updatedAt
PATCH {ws}/wikis/{wiki}/pages/{page} {"readAt": {read}, "body": {"type": "doc", "content": [{"type": "paragraph",
  "content": [{"type": "text", "text": "Ask about refunds "}, {"type": "mention", "attrs": {"userId": "{me}"}}]}]}}
  => 200"#;
    steps.run(asked).await;
}

/// A published wiki is read, searched and described to whoever asks, naming nobody; a
/// site that lets search engines index it says so, and one that is not searched is not.
#[tokio::test]
async fn a_published_wiki_is_read_searched_and_described_without_a_session() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Refund policy").await;
    mention_in(&mut steps).await;
    steps.name("long", "x".repeat(201));
    let asked = r#"
PUT {of-wiki} {"slug": "refunds", "enabled": true, "siteTitle": "Help <center>",
  "siteDescription": "All \"about\" refunds"} => 200 | kept=/
  | has {"slug": "refunds", "allowSearch": true, "allowTemplateClone": false, "allowIndexing": false}
GET {of-wiki} => 200 | is {kept}
nobody: GET /public/sites/refunds => 200 | has {"containerKind": "wiki", "siteTitle": "Help <center>"}
  | /pages/0/id is "{page}"
  | without {me} | without {username} | without {email}
nobody: GET /public/sites/refunds/pages/{page} => 200 | /title is "Refund policy"
  | without {me} | without {username} | without {email}
nobody: GET /public/sites/refunds/pages/{card} => 404
nobody: GET /public/sites/refunds/pages/{board} => 404
nobody: GET /public/sites/refunds/pages/{unknown} => 404
nobody: GET /public/sites/refunds/search?q=REFUND => 200 | /0/id is "{page}"
nobody: GET /public/sites/refunds/search?q={long} => 400
nobody: GET /public/sites/refunds/search?q=a&limit=31 => 400
nobody: GET /public/sites/refunds/search?limit=0 => 400"#;
    steps.run(asked).await;

    let (status, robots, html) = page_of(&th, "/s/refunds").await;
    let told = (status, robots.as_str());
    assert_eq!(told, (StatusCode::OK, "noindex, nofollow"));
    for held in [
        "<title>Help &lt;center&gt;</title>",
        "content=\"All &quot;about&quot; refunds\"",
        "<meta name=\"robots\" content=\"noindex, nofollow\" />",
    ] {
        assert!(html.contains(held), "{held}: {html}");
    }
    let path = steps.filled("/s/refunds/{page}");
    let (_, _, html) = page_of(&th, &path).await;
    let title = "<title>Refund policy · Help &lt;center&gt;</title>";
    assert!(html.contains(title), "{html}");

    let asked = r#"
PUT {of-wiki} {"slug": "refunds", "enabled": true, "allowSearch": false, "allowIndexing": true} => 200
nobody: GET /public/sites/refunds/search?q=refund => 404
nobody: GET /public/sites/nothing-here => 404"#;
    steps.run(asked).await;
    let (_, robots, html) = page_of(&th, "/s/refunds").await;
    assert_eq!(robots, "index, follow");
    let title = "<title>Refund policy (its container)</title>";
    assert!(html.contains(title), "{html}");
    // What is no address reaches no lookup: a NUL, a byte that is no text, a name of
    // the server's own.
    let absent = "nobody: GET /public/sites/{slug} => 404";
    for slug in ["nothing-here", "%00", "%FF%FE", "admin", "a%2Fb"] {
        steps.each("slug", &[slug], absent).await;
        let (status, _, _) = page_of(&th, &format!("/s/{slug}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "/s/{slug}");
    }
    th.teardown().await;
}

/// A client address searches sites as often as a user searches, and no more: past that
/// it is told how long to wait (429, `Retry-After`), and it still reads the site.
#[tokio::test]
async fn an_address_that_searches_a_site_too_often_is_told_to_wait() {
    let setup = Setup::local_mode();
    let setup = setup.configure(|config| config.search.search_requests_per_second = 1);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Handbook").await;
    let published = r#"PUT {of-wiki} {"slug": "handbook", "enabled": true} => 200"#;
    steps.run(published).await;
    // Two at once, then one a second: eight asked one after another meet the limit.
    let mut answers = Vec::new();
    for _ in 0..8 {
        answers.push(
            steps
                .ask("nobody: GET /public/sites/handbook/search?q=hand")
                .await,
        );
    }
    answers[0].check_ok();
    let statuses: Vec<StatusCode> = answers.iter().map(|answer| answer.status).collect();
    let held_back = |answer: &&ApiResponse| answer.status == StatusCode::TOO_MANY_REQUESTS;
    let refused = answers.iter().find(held_back);
    let refused = refused.unwrap_or_else(|| panic!("no search was held back: {statuses:?}"));
    assert!(!refused.header("retry-after").is_empty(), "{statuses:?}");
    steps.run("nobody: GET /public/sites/handbook => 200").await;
    th.teardown().await;
}

/// A search of a site is a search of the database, as a member's is: while every turn
/// of the searches of the database is taken, the server answers it 503
/// `search_unavailable` within the search's time, as it answers a member, and searches
/// it again once they are free.
#[tokio::test]
async fn a_busy_server_answers_a_search_of_a_site_503_as_it_answers_a_member() {
    let setup = Setup::local_mode();
    let setup = setup.configure(|config| config.search.timeout = Duration::from_millis(300));
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Handbook").await;
    let published = r#"PUT {of-wiki} {"slug": "handbook", "enabled": true} => 200"#;
    steps.run(published).await;

    let held = th.app.hold_searches_of_the_database().await;
    assert!(!held.is_empty(), "the server has searches of the database");
    let asked = r"
nobody: GET /public/sites/handbook/search?q=hand => 503 | because search_unavailable
GET {ws}/search?q=hand => 503 | because search_unavailable";
    steps.run(asked).await;
    drop(held);
    steps
        .run("nobody: GET /public/sites/handbook/search?q=hand => 200")
        .await;
    th.teardown().await;
}

/// A search of a site that waited its turn while the site was taken down reads nothing:
/// whether the site is still published is read in the snapshot that reads the hits, so
/// a page written after it was taken down is never found, and the search answers 404
/// as an address that opens nothing does.
#[tokio::test]
async fn a_search_that_waited_while_its_site_was_taken_down_finds_nothing() {
    let setup = Setup::local_mode();
    let setup = setup.configure(|config| config.search.timeout = Duration::from_secs(10));
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Handbook").await;
    let published =
        r#"PUT {of-wiki} {"slug": "handbook", "enabled": true, "allowSearch": true} => 200"#;
    steps.run(published).await;

    let mut searching = steps.clone();
    let held = th.app.hold_searches_of_the_database().await;
    let taken_down = async {
        // The search is let in and waits for a turn of the database meanwhile.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let asked = r#"
PUT {of-wiki} {"slug": "handbook", "enabled": false} => 200
POST {ws}/wikis/{wiki}/pages {"title": "Hand-off of the secret plan"} => 201"#;
        steps.run(asked).await;
        drop(held);
    };
    let search = "nobody: GET /public/sites/handbook/search?q=secret => 404 | without secret plan";
    tokio::join!(searching.run(search), taken_down);
    th.teardown().await;
}

/// An address is four to sixty-four small letters, digits and hyphens, none the server
/// keeps, and one over the server; what a site says is held to its bounds; and what is
/// of a user's own space is not published.
#[tokio::test]
async fn an_address_is_checked_and_held_by_one_site() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Docs").await;
    let slugs = [
        "",
        "abc",
        "Docs",
        "-docs",
        "docs-",
        "do_cs",
        "admin",
        "well-known",
    ];
    let refused = r#"PUT {of-board} {"slug": "{slug}"} => 400 | at /slug"#;
    steps.each("slug", &slugs, refused).await;
    steps.name("long", "t".repeat(121));
    steps.name("own", own_workspace(&th.client).await.id);
    let asked = r#"
PUT {of-board} {"slug": "docs", "siteTitle": "{long}"} => 400 | at /siteTitle
PUT {of-board} {"slug": "docs", "nobody": true} => 400
PUT {of-board} {"slug": "docs"} => 200
PUT {of-wiki} {"slug": "docs"} => 409 | because slug_taken
PUT {ws}/containers/{unknown}/public-site {"slug": "else"} => 404
POST /w/{own}/boards {"visibility": "private"} => 201 | own-board=/id
PUT /w/{own}/containers/{own-board}/public-site {"slug": "my-own", "enabled": true} => 403"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// While the organization's public links are off no site of it is read, found, shown
/// or copied, and none is enabled; a site taken down is not there either, nor is one
/// whose container is in the trash: restored, the site comes back turned off at its
/// address, and is published again only by its admins.
#[tokio::test]
async fn the_organizations_public_links_and_the_trash_take_a_site_down() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Roadmap").await;
    steps.name("org", crate::org_admin::org_of(&th).await);
    let site = r#"{"slug": "roadmap", "enabled": true, "allowTemplateClone": true}"#;
    steps.name("site", site);
    let asked = r#"
PUT {of-board} {site} => 200
nobody: GET /public/sites/roadmap => 200 | /cards/0/id is "{card}" | /allowTemplateClone is true
PATCH /org/{org} {"publicLinks": false} => 200
nobody: GET /public/sites/roadmap => 404
nobody: GET /public/sites/roadmap/search?q=road => 404
nobody: GET /public/sites/roadmap/pages/{card} => 404"#;
    steps.run(asked).await;
    assert_eq!(page_of(&th, "/s/roadmap").await.0, StatusCode::NOT_FOUND);
    // The site comes back with the board, turned off, at its address.
    let asked = r#"
member: POST /public/sites/roadmap/clone {"workspaceId": "{workspace}"} => 404
PUT {of-board} {site} => 403 | because public_links_off
PUT {of-board} {"slug": "roadmap", "enabled": false} => 200
PATCH /org/{org} {"publicLinks": true} => 200
nobody: GET /public/sites/roadmap => 404
PUT {of-board} {site} => 200
nobody: GET /public/sites/roadmap => 200
DELETE {ws}/containers/{board} => 204
nobody: GET /public/sites/roadmap => 404
POST {ws}/containers/{board}/restore {} => 200
nobody: GET /public/sites/roadmap => 404
GET {of-board} => 200 | has {"slug": "roadmap", "enabled": false}
PUT {of-board} {site} => 200
nobody: GET /public/sites/roadmap => 200
DELETE {of-board} => 204
nobody: GET /public/sites/roadmap => 404"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A site is copied into a workspace of another organization by a reader signed in
/// there: the copy is the reader's, holds the pages and their bodies, and nothing of
/// the people of the site: no writer, no mention, no comment, no member. A member of
/// the site's own workspace copies it there, beside the container it came from.
#[tokio::test]
async fn a_site_is_copied_into_another_organization_without_its_people() {
    let setup = Setup::local_mode().configure(open);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Onboarding").await;
    mention_in(&mut steps).await;
    a_readers_organization(&mut steps).await;
    steps.identify("member").await;
    let asked = r#"
POST {ws}/wikis/{wiki}/pages/{page}/comments {"body": {says a comment}} => 201
PUT {of-wiki} {"slug": "onboarding", "enabled": true} => 200
member: POST /public/sites/onboarding/clone {"workspaceId": "{theirs}"} => 404
PUT {of-wiki} {"slug": "onboarding", "enabled": true, "allowTemplateClone": true} => 200
nobody: POST /public/sites/onboarding/clone {"workspaceId": "{theirs}"} => 401
member: POST /public/sites/onboarding/clone {"workspaceId": "{unknown}"} => 404
member: POST /public/sites/onboarding/clone {"workspaceId": "{theirs}"} => 201 | copy=/container/id
  | without {me} | without {username} | without {email}
member: GET /w/{theirs}/wikis/{copy}/pages => 200 | copied=/0/id | ids=/*/id
  | without {me} | without {username} | without {email}
member: GET /w/{theirs}/wikis/{copy}/pages/{copied} => 200 | /createdBy is "{member}" | with Ask about refunds
  | without {me} | without {username} | without {email}
member: GET /w/{theirs}/wikis/{copy}/pages/{copied}/comments => 200 | is []
member: GET /w/{theirs}/containers/{copy}/members => 200
  | without {me} | without {username} | without {email}
POST /public/sites/onboarding/clone {"workspaceId": "{workspace}"} => 201 | /container/id not "{wiki}"
  | beside=/container/id"#;
    steps.run(asked).await;
    let pages = steps.json("{ids}").as_array().map_or(0, Vec::len);
    steps.name("pages", pages.to_string());
    steps
        .run("GET {ws}/wikis/{beside}/pages => 200 | len {pages}")
        .await;
    th.teardown().await;
}

/// A board's site is copied with its cards and views, but not its card templates, its
/// comments, nor the people its person properties name; nor are they shown.
#[tokio::test]
async fn a_board_site_is_copied_without_its_people_templates_or_comments() {
    let setup = Setup::local_mode().configure(open);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Tasks").await;
    a_readers_organization(&mut steps).await;
    let asked = r#"
PATCH {ws}/containers/{board} {"updatedCardProperties": [
  {"id": "owner", "name": "Owner", "type": "person", "options": []}]} => 200
POST {ws}/boards/{board}/cards {"title": "Given", "properties": {"owner": "{me}"}} => 201 | given=/id
POST {ws}/boards/{board}/cards {"title": "A template", "isTemplate": true} => 201
POST {ws}/boards/{board}/cards/{given}/comments {"body": {says a comment}} => 201
PUT {of-board} {"slug": "tasks", "enabled": true, "allowTemplateClone": true} => 200
nobody: GET /public/sites/tasks => 200 | without A template
  | without {me} | without {username} | without {email}
nobody: GET /public/sites/tasks/search?q=given => 200 | /0/id is "{given}"
  | without {me} | without {username} | without {email}
nobody: GET /public/sites/tasks/pages/{given} => 200
  | without {me} | without {username} | without {email}
member: POST /public/sites/tasks/clone {"workspaceId": "{theirs}"} => 201 | copy=/container/id"#;
    steps.run(asked).await;
    let asked = r"
member: GET /w/{theirs}/boards/{copy}/cards => 200 | without A template
  | without {me} | without {username} | without {email}";
    let listed = steps.run(asked).await.value();
    let mut cards = listed.as_array().expect("cards").iter();
    let given = cards.find(|card| card["title"] == "Given");
    let given = given.expect("the card is copied");
    steps.name("copied", crate::diaries::text_of(given, "id"));
    let asked = r"
member: GET /w/{theirs}/boards/{copy}/cards/{copied}/comments => 200 | without a comment";
    steps.run(asked).await;
    th.teardown().await;
}

/// A reference in a card's body keeps its identifier on the site for a card the site
/// shows, and not for a card template, which the site does not show.
#[tokio::test]
async fn a_reference_to_a_card_template_keeps_no_identifier_on_the_site() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Linked").await;
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "A template", "isTemplate": true} => 201 | template=/id
POST {ws}/boards/{board}/cards {"title": "Other"} => 201 | other=/id
POST {ws}/boards/{board}/cards {"title": "Names both", "body": {"type": "doc", "content": [{"type": "paragraph",
  "content": [{"type": "reference", "attrs": {"id": "{other}"}}, {"type": "reference", "attrs": {"id": "{template}"}}]}
  ]}} => 201 | both=/id
PUT {of-board} {"slug": "linked", "enabled": true} => 200
nobody: GET /public/sites/linked/pages/{both} => 200 | with {other} | without {template}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A site serves the files it shows, those of its cards' bodies, and no other file of its
/// board: not an attachment's, nor one no block shows. A copy takes those files alone.
/// Search engines are told not to index what the site's API answers, nor its files
/// unless the site lets them index its pages. The page of what is not the site's is the
/// site's page, missing (404).
#[tokio::test]
async fn a_site_serves_and_copies_only_the_files_it_shows() {
    let setup = Setup::local_mode().configure(open);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Assets").await;
    a_readers_organization(&mut steps).await;
    for name in ["shown.png", "internal.pdf", "loose.txt"] {
        let board = steps.named("board");
        let uploaded = upload_in(&th.client, TEST_WORKSPACE_ID, board, name, b"bytes").await;
        steps.name(name, uploaded_id(&uploaded));
    }
    let asked = r#"
POST {ws}/boards/{board}/cards {"title": "Shows", "body": {"type": "doc", "content": [
  {"type": "image", "attrs": {"fileId": "{shown.png}"}}]}} => 201 | shows=/id
POST {ws}/boards/{board}/cards/{shows}/attachments {"fileId": "{internal.pdf}"} => 201
PUT {of-board} {"slug": "assets", "enabled": true, "allowTemplateClone": true} => 200
nobody: GET /public/sites/assets/files/{internal.pdf} => 404
nobody: GET /public/sites/assets/files/{loose.txt} => 404"#;
    steps.run(asked).await;
    let robots = async |steps: &Steps, path: &str| {
        let answer = steps
            .ask(&format!("nobody: GET /public/sites/{path}"))
            .await;
        answer.check_ok();
        answer.header("x-robots-tag")
    };
    let shown = "assets/files/{shown.png}";
    assert_eq!(robots(&steps, shown).await, "noindex, nofollow");
    assert_eq!(robots(&steps, "assets").await, "noindex, nofollow");
    let (status, _, _) = page_of(&th, &steps.filled("/s/assets/{shows}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, html) = page_of(&th, &steps.filled("/s/assets/{page}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let title = "<title>Assets (its container)</title>";
    assert!(html.contains(title), "{html}");
    let asked = r#"
PUT {of-board} {"slug": "assets", "enabled": true, "allowTemplateClone": true, "allowIndexing": true} => 200"#;
    steps.run(asked).await;
    assert_eq!(robots(&steps, shown).await, "");
    assert_eq!(robots(&steps, "assets").await, "noindex, nofollow");
    let asked = r#"
member: POST /public/sites/assets/clone {"workspaceId": "{theirs}"} => 201 | copy=/container/id
member: GET /w/{theirs}/containers/{copy}/files => 200 | with shown.png | without internal.pdf | without loose.txt"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A copy asked of an address is checked as a read of it is: one without a workspace is
/// refused before any site is looked up, and the copies of addresses that open nothing
/// count against the client's address, which every site's reads then hold back.
#[tokio::test]
async fn copies_of_addresses_that_open_nothing_count_against_the_client() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = with_containers(&th, "open", "Guide").await;
    let asked = r#"
PUT {of-wiki} {"slug": "guide", "enabled": true, "allowTemplateClone": true} => 200
member: POST /public/sites/guide/clone {"workspaceId": ""} => 400
member: POST /public/sites/no-such-site/clone {"workspaceId": ""} => 400"#;
    steps.run(asked).await;
    for at in 0..fvoci_server::app::MAX_SHARED_READ_FAILURES {
        steps.name("at", at.to_string());
        let asked = r#"
member: POST /public/sites/guess-{at}/clone {"workspaceId": "{workspace}"} => 404"#;
        steps.run(asked).await;
    }
    let asked = r#"
member: POST /public/sites/guide/clone {"workspaceId": "{workspace}"} => 429
nobody: GET /public/sites/guide => 429"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// A site shows its pages as accepted, and its copy holds them so: the text of a
/// suggested insertion nobody accepted is not there, a suggested deletion's is plain
/// text, and no mark of a suggestion or of an inline comment, nor its writer, its time
/// or its thread, reaches a reader or the copy, which takes none of the page's threads.
#[tokio::test]
async fn a_site_shows_and_copies_its_pages_as_accepted() {
    const AS_ACCEPTED: &str = "200 | without {suggestion} | without {thread} | without {me} \
         | without 1765000000000 | without proposed | without marks";
    let setup = Setup::local_mode().configure(open);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Field guide").await;
    a_readers_organization(&mut steps).await;
    // The page has a suggested insertion, a suggested deletion (both by the first user) and
    // the anchor of an inline thread started on it.
    steps.name("suggestion", fvoci_model::new_id());
    steps.name("meta", steps.filled("{suggestion}|{me}|1765000000000"));
    let asked = r#"
POST {ws}/blocks/{page}/inline-threads {"anchorQuote": "noted", "body": "a note"} => 201 | thread=/id
GET {ws}/wikis/{wiki}/pages/{page} => 200 | read=/updatedAt
PATCH {ws}/wikis/{wiki}/pages/{page} {"readAt": {read}, "body": {"type": "doc", "content": [{"type": "paragraph",
  "content": [{"type": "text", "text": "kept "},
  {"type": "text", "text": "proposed ", "marks": [{"type": "suggestionInsert", "attrs": {"meta": "{meta}"}}]},
  {"type": "text", "text": "withdrawn ", "marks": [{"type": "suggestionDelete", "attrs": {"meta": "{meta}"}}]},
  {"type": "text", "text": "noted", "marks": [{"type": "inlineComment", "attrs": {"threadId": "{thread}"}}]}
  ]}]}} => 200
PUT {of-wiki} {"slug": "field-guide", "enabled": true, "allowTemplateClone": true} => 200
member: POST /public/sites/field-guide/clone {"workspaceId": "{theirs}"} => 201 | copy=/container/id
member: GET /w/{theirs}/wikis/{copy}/pages => 200 | copied=/0/id
member: GET /w/{theirs}/blocks/{copied}/inline-threads => 200 | is []"#;
    steps.run(asked).await;
    for page in [
        "nobody: GET /public/sites/field-guide/pages/{page}",
        "member: GET /w/{theirs}/wikis/{copy}/pages/{copied}",
    ] {
        let page = steps.run(&format!("{page} => {AS_ACCEPTED}")).await;
        // The words of the page's paragraph, whichever nodes hold them.
        let body = page.value();
        let nodes = body["body"]["content"][0]["content"].as_array();
        let words = nodes.into_iter().flatten().map(|node| &node["text"]);
        let said: String = words.filter_map(Value::as_str).collect();
        assert_eq!(said, "kept withdrawn noted", "{}", page.text());
    }
    th.teardown().await;
}

/// A board's site names no board a two-way relation of it is paired with (29N), as its
/// share link names none: the property stays a relation, without the other board or its
/// half. The site's copy keeps neither, nor the board's card ID prefix.
#[tokio::test]
async fn a_board_site_names_no_board_its_relations_are_paired_with() {
    let setup = Setup::local_mode().configure(open);
    let th = setup.start().await.init_basic().await;
    let mut steps = with_containers(&th, "private", "Roadmap").await;
    a_readers_organization(&mut steps).await;
    let hidden = made(&th.client, TEST_WS, "private", "Plans").await;
    steps.name("hidden", hidden.board);
    let asked = r#"
PATCH {ws}/containers/{board} {"cardIdPrefix": "ROAD"} => 200
PATCH {ws}/containers/{board} {"updatedCardProperties": [{"id": "plans", "name": "Plans", "type": "relation",
  "pairedBoardId": "{hidden}", "pairedPropertyId": "roadmap"}]} => 200
PUT {of-board} {"slug": "roadmap", "enabled": true, "allowTemplateClone": true} => 200
nobody: GET /public/sites/roadmap => 200 | without {hidden} | /cardProperties some {"id": "plans",
  "type": "relation"} | without pairedBoardId | without pairedPropertyId
member: POST /public/sites/roadmap/clone {"workspaceId": "{theirs}"} => 201 | /container/cardIdPrefix is null
  | without {hidden}"#;
    steps.run(asked).await;
    th.teardown().await;
}

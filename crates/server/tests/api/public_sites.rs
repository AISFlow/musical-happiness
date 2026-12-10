//! A board's or a wiki's site (`/s/{slug}`): its settings for the container's admins,
//! what anybody reads and finds of it without a session, the head of its page, the
//! organization's kill switch, its search as a search of the database, and its copy into
//! another organization, which holds nothing of the people it came from.

use fvoci_model::{OrgKind, UserWorkspace};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{
    ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer, UNKNOWN_ID,
};
use crate::content_search::search;
use crate::files::{upload_in, uploaded_id};
use crate::references::made;

/// A server where an account starts organizations of its own: a reader's elsewhere.
fn open(config: &mut fvoci_server::config::Configuration) {
    "open".clone_into(&mut config.org_creation);
}

fn settings(container: &str) -> String {
    format!("{TEST_WS}/containers/{container}/public-site")
}

/// The site's settings as `owner` keeps them.
async fn publish(owner: &Client, container: &str, site: Value) -> ApiResponse {
    owner.put(&settings(container), &site).await
}

/// The page `/s/...` of the server, as a browser asks for it: status, `X-Robots-Tag`,
/// and the HTML.
async fn page_of(th: &TestServer, path: &str) -> (StatusCode, String, String) {
    let answer = Client::send(th.anonymous().raw_request(Method::GET, path)).await;
    (answer.status, answer.header("x-robots-tag"), answer.text())
}

/// Checks that `text` names none of `people`; an empty name (no username) names nobody.
#[track_caller]
fn names_nobody(text: &str, people: &[&str]) {
    for person in people.iter().filter(|person| !person.is_empty()) {
        assert!(!text.contains(person), "{person} is named: {text}");
    }
}

/// A page whose body mentions `who`, as `owner` writes it.
async fn mention_in(owner: &Client, wiki: &str, page: &str, who: &str) {
    let path = format!("{TEST_WS}/wikis/{wiki}/pages/{page}");
    let read_at = owner.get(&path).await.value()["updatedAt"].clone();
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "Ask about refunds "},
        {"type": "mention", "attrs": {"userId": who}},
    ]}]});
    owner
        .patch(&path, &json!({"readAt": read_at, "body": body}))
        .await
        .check_ok();
}

/// A published wiki is read, searched and described to whoever asks, naming nobody; a
/// site that lets search engines index it says so, and one that is not searched is not.
#[tokio::test]
async fn a_published_wiki_is_read_searched_and_described_without_a_session() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let me = owner.me().await;
    let mine = made(owner, TEST_WS, "private", "Refund policy").await;
    mention_in(owner, &mine.wiki, &mine.page, &me.id).await;
    let site = json!({"slug": "refunds", "enabled": true,
        "siteTitle": "Help <center>", "siteDescription": "All \"about\" refunds"});
    let kept: Value = publish(owner, &mine.wiki, site).await.ok_json();
    assert_eq!(
        (
            &kept["slug"],
            &kept["allowSearch"],
            &kept["allowTemplateClone"],
            &kept["allowIndexing"]
        ),
        (
            &json!("refunds"),
            &json!(true),
            &json!(false),
            &json!(false)
        ),
        "{kept}"
    );
    assert_eq!(owner.get(&settings(&mine.wiki)).await.value(), kept);
    let people = [me.id.as_str(), me.username.as_str(), me.email.as_str()];

    let anonymous = th.anonymous();
    let shell = anonymous.get("/public/sites/refunds").await;
    shell.check_ok();
    assert_eq!(shell.value()["containerKind"], json!("wiki"));
    assert_eq!(shell.value()["siteTitle"], json!("Help <center>"));
    assert_eq!(shell.value()["pages"][0]["id"], json!(mine.page));
    names_nobody(&shell.text(), &people);
    let page = anonymous
        .get(&format!("/public/sites/refunds/pages/{}", mine.page))
        .await;
    page.check_ok();
    assert_eq!(page.value()["title"], json!("Refund policy"));
    names_nobody(&page.text(), &people);
    for elsewhere in [&mine.card, &mine.board, UNKNOWN_ID] {
        let path = format!("/public/sites/refunds/pages/{elsewhere}");
        anonymous.get(&path).await.check_not_found();
    }
    let hits = anonymous.get("/public/sites/refunds/search?q=REFUND").await;
    assert_eq!(hits.value()[0]["id"], json!(mine.page), "{}", hits.text());
    let long = "x".repeat(201);
    for refused in [
        format!("q={long}"),
        "q=a&limit=31".to_owned(),
        "limit=0".to_owned(),
    ] {
        let path = format!("/public/sites/refunds/search?{refused}");
        anonymous.get(&path).await.check_bad_request();
    }

    let (status, robots, html) = page_of(&th, "/s/refunds").await;
    assert_eq!(
        (status, robots.as_str()),
        (StatusCode::OK, "noindex, nofollow")
    );
    assert!(
        html.contains("<title>Help &lt;center&gt;</title>"),
        "{html}"
    );
    assert!(
        html.contains("content=\"All &quot;about&quot; refunds\""),
        "{html}"
    );
    assert!(html.contains("<meta name=\"robots\" content=\"noindex, nofollow\" />"));
    let (_, _, html) = page_of(&th, &format!("/s/refunds/{}", mine.page)).await;
    assert!(
        html.contains("<title>Refund policy · Help &lt;center&gt;</title>"),
        "{html}"
    );

    let quiet = json!({"slug": "refunds", "enabled": true, "allowSearch": false,
        "allowIndexing": true});
    publish(owner, &mine.wiki, quiet).await.check_ok();
    let path = "/public/sites/refunds/search?q=refund";
    anonymous.get(path).await.check_not_found();
    let (_, robots, html) = page_of(&th, "/s/refunds").await;
    assert_eq!(robots, "index, follow");
    assert!(
        html.contains("<title>Refund policy (its container)</title>"),
        "{html}"
    );
    let (status, _, _) = page_of(&th, "/s/nothing-here").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    anonymous
        .get("/public/sites/nothing-here")
        .await
        .check_not_found();
    // What is no address reaches no lookup: a NUL, a byte that is no text, a name of
    // the server's own.
    for slug in ["%00", "%FF%FE", "admin", "a%2Fb"] {
        let path = format!("/public/sites/{slug}");
        anonymous.get(&path).await.check_not_found();
        let (status, _, _) = page_of(&th, &format!("/s/{slug}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "/s/{slug}");
    }
    th.teardown().await;
}

/// A client address searches sites as often as a user searches, and no more: past that
/// it is told how long to wait (429, `Retry-After`), and it still reads the site.
#[tokio::test]
async fn an_address_that_searches_a_site_too_often_is_told_to_wait() {
    let th = Setup::local_mode()
        .configure(|config| config.search.search_requests_per_second = 1)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Handbook").await;
    let site = json!({"slug": "handbook", "enabled": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    let anonymous = th.anonymous();
    // Two at once, then one a second: eight asked one after another meet the limit.
    let mut answers = Vec::new();
    for _ in 0..8 {
        answers.push(anonymous.get("/public/sites/handbook/search?q=hand").await);
    }
    answers[0].check_ok();
    let statuses: Vec<StatusCode> = answers.iter().map(|answer| answer.status).collect();
    let refused = answers
        .iter()
        .find(|answer| answer.status == StatusCode::TOO_MANY_REQUESTS)
        .unwrap_or_else(|| panic!("no search was held back: {statuses:?}"));
    assert!(!refused.header("retry-after").is_empty(), "{statuses:?}");
    anonymous.get("/public/sites/handbook").await.check_ok();
    th.teardown().await;
}

/// A search of a site is a search of the database, as a member's is: while every turn
/// of the searches of the database is taken, the server answers it 503
/// `search_unavailable` within the search's time, as it answers a member, and searches
/// it again once they are free.
#[tokio::test]
async fn a_busy_server_answers_a_search_of_a_site_503_as_it_answers_a_member() {
    let th = Setup::local_mode()
        .configure(|config| config.search.timeout = std::time::Duration::from_millis(300))
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Handbook").await;
    let site = json!({"slug": "handbook", "enabled": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    let anonymous = th.anonymous();
    let path = "/public/sites/handbook/search?q=hand";

    let held = th.app.hold_searches_of_the_database().await;
    assert!(!held.is_empty(), "the server has searches of the database");
    let reader = anonymous.get(path).await;
    let member = search(owner, TEST_WS, "hand").await;
    drop(held);
    let free = anonymous.get(path).await;
    th.teardown().await;

    for (who, answer) in [("a reader", &reader), ("a member", &member)] {
        answer.check_status(StatusCode::SERVICE_UNAVAILABLE);
        let problem = answer.check_problem();
        assert_eq!(problem["reason"], "search_unavailable", "{who}: {problem}");
    }
    free.check_ok();
}

/// A search of a site that waited its turn while the site was taken down reads nothing:
/// whether the site is still published is read in the snapshot that reads the hits, so
/// a page written after it was taken down is never found, and the search answers 404
/// as an address that opens nothing does.
#[tokio::test]
async fn a_search_that_waited_while_its_site_was_taken_down_finds_nothing() {
    let th = Setup::local_mode()
        .configure(|config| config.search.timeout = std::time::Duration::from_secs(10))
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Handbook").await;
    let site = json!({"slug": "handbook", "enabled": true, "allowSearch": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    let anonymous = th.anonymous();
    let pages = format!("{TEST_WS}/wikis/{}/pages", mine.wiki);

    let held = th.app.hold_searches_of_the_database().await;
    let taken_down = async {
        // The search is let in and waits for a turn of the database meanwhile.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let down = json!({"slug": "handbook", "enabled": false});
        publish(owner, &mine.wiki, down).await.check_ok();
        let secret = json!({"title": "Hand-off of the secret plan"});
        owner.post(&pages, &secret).await.check_created();
        drop(held);
    };
    let (answer, ()) = tokio::join!(
        anonymous.get("/public/sites/handbook/search?q=secret"),
        taken_down
    );
    th.teardown().await;

    answer.check_status(StatusCode::NOT_FOUND);
    assert!(!answer.text().contains("secret plan"), "{}", answer.text());
}

/// An address is four to sixty-four small letters, digits and hyphens, none the server
/// keeps, and one over the server; what a site says is held to its bounds; and what is
/// of a user's own space is not published.
#[tokio::test]
async fn an_address_is_checked_and_held_by_one_site() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Docs").await;
    for slug in [
        "",
        "abc",
        "Docs",
        "-docs",
        "docs-",
        "do_cs",
        "admin",
        "well-known",
    ] {
        let refused = publish(owner, &mine.board, json!({"slug": slug})).await;
        refused.check_bad_request();
        assert_eq!(refused.refused_at(), "/slug", "{slug}: {}", refused.text());
    }
    let long = json!({"slug": "docs", "siteTitle": "t".repeat(121)});
    let refused = publish(owner, &mine.board, long).await;
    assert_eq!(refused.refused_at(), "/siteTitle", "{}", refused.text());
    let unknown = json!({"slug": "docs", "nobody": true});
    publish(owner, &mine.board, unknown)
        .await
        .check_bad_request();

    publish(owner, &mine.board, json!({"slug": "docs"}))
        .await
        .check_ok();
    let taken = publish(owner, &mine.wiki, json!({"slug": "docs"})).await;
    taken.check_status(StatusCode::CONFLICT);
    assert_eq!(taken.error_reason(), "slug_taken", "{}", taken.text());
    publish(owner, UNKNOWN_ID, json!({"slug": "else"}))
        .await
        .check_not_found();

    let workspaces: Vec<UserWorkspace> = owner.get("/users/me/workspaces").await.ok_json();
    let own = workspaces
        .iter()
        .find(|workspace| workspace.kind == OrgKind::Personal)
        .expect("a space of one's own");
    let own_ws = format!("/w/{}", own.id);
    let board = owner
        .post(
            &format!("{own_ws}/boards"),
            &json!({"visibility": "private"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("a board")
        .to_owned();
    let path = format!("{own_ws}/containers/{board}/public-site");
    owner
        .put(&path, &json!({"slug": "my-own", "enabled": true}))
        .await
        .check_forbidden();
    th.teardown().await;
}

/// While the organization's public links are off no site of it is read, found, shown
/// or copied, and none is enabled; a site taken down is not there either, nor is one
/// whose container is in the trash: restored, the site comes back turned off at its
/// address, and is published again only by its admins.
#[tokio::test]
async fn the_organizations_public_links_and_the_trash_take_a_site_down() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Roadmap").await;
    let site = json!({"slug": "roadmap", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.board, site.clone()).await.check_ok();
    let anonymous = th.anonymous();
    let shell = anonymous.get("/public/sites/roadmap").await;
    assert_eq!(
        shell.value()["cards"][0]["id"],
        json!(mine.card),
        "{}",
        shell.text()
    );
    assert_eq!(shell.value()["allowTemplateClone"], json!(true));

    let org = crate::org_admin::org_of(&th).await;
    let switch = |on: bool| json!({"publicLinks": on});
    owner
        .patch(&format!("/org/{org}"), &switch(false))
        .await
        .check_ok();
    let card = format!("/public/sites/roadmap/pages/{}", mine.card);
    for path in [
        "/public/sites/roadmap",
        "/public/sites/roadmap/search?q=road",
        &card,
    ] {
        anonymous.get(path).await.check_not_found();
    }
    assert_eq!(page_of(&th, "/s/roadmap").await.0, StatusCode::NOT_FOUND);
    let workspace = json!({"workspaceId": crate::common::TEST_WORKSPACE_ID});
    let clone = th
        .client2
        .post("/public/sites/roadmap/clone", &workspace)
        .await;
    clone.check_not_found();
    let refused = publish(owner, &mine.board, site.clone()).await;
    refused.check_forbidden();
    assert_eq!(refused.error_reason(), "public_links_off");
    let down = json!({"slug": "roadmap", "enabled": false});
    publish(owner, &mine.board, down).await.check_ok();
    owner
        .patch(&format!("/org/{org}"), &switch(true))
        .await
        .check_ok();
    anonymous
        .get("/public/sites/roadmap")
        .await
        .check_not_found();
    publish(owner, &mine.board, site.clone()).await.check_ok();
    anonymous.get("/public/sites/roadmap").await.check_ok();

    let board = format!("{TEST_WS}/containers/{}", mine.board);
    owner.delete(&board).await.check_no_content();
    anonymous
        .get("/public/sites/roadmap")
        .await
        .check_not_found();
    owner
        .post(&format!("{board}/restore"), &json!({}))
        .await
        .check_ok();
    anonymous
        .get("/public/sites/roadmap")
        .await
        .check_not_found();
    // The site comes back with the board, turned off, at its address.
    let back = owner.get(&settings(&mine.board)).await.value();
    assert_eq!(
        (&back["slug"], &back["enabled"]),
        (&json!("roadmap"), &json!(false)),
        "{back}"
    );
    publish(owner, &mine.board, site).await.check_ok();
    anonymous.get("/public/sites/roadmap").await.check_ok();
    owner
        .delete(&settings(&mine.board))
        .await
        .check_no_content();
    anonymous
        .get("/public/sites/roadmap")
        .await
        .check_not_found();
    th.teardown().await;
}

/// A site is copied into a workspace of another organization by a reader signed in
/// there: the copy is the reader's, holds the pages and their bodies, and nothing of
/// the people of the site: no writer, no mention, no comment, no member. A member of
/// the site's own workspace copies it there, beside the container it came from.
#[tokio::test]
async fn a_site_is_copied_into_another_organization_without_its_people() {
    let th = Setup::local_mode()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let me = owner.me().await;
    let mine = made(owner, TEST_WS, "private", "Onboarding").await;
    mention_in(owner, &mine.wiki, &mine.page, &me.id).await;
    let said = json!({"body": {"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "a comment"}]},
    ]}});
    let comments = format!("{TEST_WS}/wikis/{}/pages/{}/comments", mine.wiki, mine.page);
    owner.post(&comments, &said).await.check_created();
    let site = json!({"slug": "onboarding", "enabled": true});
    publish(owner, &mine.wiki, site).await.check_ok();

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let path = "/public/sites/onboarding/clone";
    reader.post(path, &into).await.check_not_found();
    let site = json!({"slug": "onboarding", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    th.anonymous().post(path, &into).await.check_unauthorized();
    let elsewhere = json!({"workspaceId": UNKNOWN_ID});
    reader.post(path, &elsewhere).await.check_not_found();

    let copied = reader.post(path, &into).await;
    copied.check_created();
    let copy = copied.value()["container"]["id"]
        .as_str()
        .expect("a copy")
        .to_owned();
    let reader_id = reader.me().await.id;
    let people = [me.id.as_str(), me.username.as_str(), me.email.as_str()];
    names_nobody(&copied.text(), &people);
    let at = format!("/w/{}", theirs.id);
    let tree = reader.get(&format!("{at}/wikis/{copy}/pages")).await;
    tree.check_ok();
    names_nobody(&tree.text(), &people);
    let page_id = tree.value()[0]["id"].as_str().expect("a page").to_owned();
    let page = reader
        .get(&format!("{at}/wikis/{copy}/pages/{page_id}"))
        .await;
    assert_eq!(
        page.value()["createdBy"],
        json!(reader_id),
        "{}",
        page.text()
    );
    assert!(page.text().contains("Ask about refunds"), "{}", page.text());
    names_nobody(&page.text(), &people);
    let comments = reader
        .get(&format!("{at}/wikis/{copy}/pages/{page_id}/comments"))
        .await;
    assert_eq!(comments.value(), json!([]), "{}", comments.text());
    let members = reader.get(&format!("{at}/containers/{copy}/members")).await;
    names_nobody(&members.text(), &people);

    let home = json!({"workspaceId": TEST_WORKSPACE_ID});
    let beside = owner.post(path, &home).await;
    beside.check_created();
    let beside = beside.value()["container"]["id"].clone();
    assert_ne!(beside, json!(mine.wiki));
    let pages = owner
        .get(&format!(
            "{TEST_WS}/wikis/{}/pages",
            beside.as_str().unwrap_or_default()
        ))
        .await;
    assert_eq!(
        pages.value().as_array().map(Vec::len),
        tree.value().as_array().map(Vec::len)
    );
    th.teardown().await;
}

/// A board's site is copied with its cards and views, but not its card templates, its
/// comments, nor the people its person properties name; nor are they shown.
#[tokio::test]
async fn a_board_site_is_copied_without_its_people_templates_or_comments() {
    let th = Setup::local_mode()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let me = owner.me().await;
    let people = [me.id.as_str(), me.username.as_str(), me.email.as_str()];
    let mine = made(owner, TEST_WS, "private", "Tasks").await;
    let person = json!({"updatedCardProperties": [
        {"id": "owner", "name": "Owner", "type": "person", "options": []},
    ]});
    let board = format!("{TEST_WS}/containers/{}", mine.board);
    owner.patch(&board, &person).await.check_ok();
    let cards = format!("{TEST_WS}/boards/{}/cards", mine.board);
    let given = json!({"title": "Given", "properties": {"owner": me.id}});
    let given = owner.post(&cards, &given).await.value()["id"]
        .as_str()
        .expect("a card")
        .to_owned();
    let template = json!({"title": "A template", "isTemplate": true});
    owner.post(&cards, &template).await.check_created();
    let said = json!({"body": {"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "a comment"}]},
    ]}});
    let comments = format!("{cards}/{given}/comments");
    owner.post(&comments, &said).await.check_created();
    let site = json!({"slug": "tasks", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.board, site).await.check_ok();

    let shell = th.anonymous().get("/public/sites/tasks").await;
    shell.check_ok();
    assert!(!shell.text().contains("A template"), "{}", shell.text());
    names_nobody(&shell.text(), &people);
    let hits = th
        .anonymous()
        .get("/public/sites/tasks/search?q=given")
        .await;
    assert_eq!(hits.value()[0]["id"], json!(given), "{}", hits.text());
    names_nobody(&hits.text(), &people);
    let card = format!("/public/sites/tasks/pages/{given}");
    names_nobody(&th.anonymous().get(&card).await.text(), &people);

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let copied = reader.post("/public/sites/tasks/clone", &into).await;
    copied.check_created();
    let copy = copied.value()["container"]["id"]
        .as_str()
        .expect("a copy")
        .to_owned();
    let at = format!("/w/{}", theirs.id);
    let listed = reader.get(&format!("{at}/boards/{copy}/cards")).await;
    listed.check_ok();
    names_nobody(&listed.text(), &people);
    assert!(!listed.text().contains("A template"), "{}", listed.text());
    let copied_card = listed
        .value()
        .as_array()
        .expect("cards")
        .iter()
        .find(|card| card["title"] == json!("Given"))
        .and_then(|card| card["id"].as_str())
        .expect("the card is copied")
        .to_owned();
    let path = format!("{at}/boards/{copy}/cards/{copied_card}/comments");
    let comments = reader.get(&path).await;
    assert!(
        !comments.text().contains("a comment"),
        "{}",
        comments.text()
    );
    th.teardown().await;
}

/// A reference in a card's body keeps its identifier on the site for a card the site
/// shows, and not for a card template, which the site does not show.
#[tokio::test]
async fn a_reference_to_a_card_template_keeps_no_identifier_on_the_site() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Linked").await;
    let cards = format!("{TEST_WS}/boards/{}/cards", mine.board);
    let id_of = |answer: ApiResponse| answer.value()["id"].as_str().expect("a card").to_owned();
    let template = json!({"title": "A template", "isTemplate": true});
    let template = id_of(owner.post(&cards, &template).await);
    let other = id_of(owner.post(&cards, &json!({"title": "Other"})).await);
    let refer = |id: &str| json!({"type": "reference", "attrs": {"id": id}});
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [refer(&other), refer(&template)]},
    ]});
    let card = json!({"title": "Names both", "body": body});
    let card = id_of(owner.post(&cards, &card).await);
    publish(
        owner,
        &mine.board,
        json!({"slug": "linked", "enabled": true}),
    )
    .await
    .check_ok();
    let page = th
        .anonymous()
        .get(&format!("/public/sites/linked/pages/{card}"))
        .await;
    page.check_ok();
    assert!(page.text().contains(&other), "{}", page.text());
    assert!(!page.text().contains(&template), "{}", page.text());
    th.teardown().await;
}

/// A site serves the files it shows, those of its cards' bodies, and no other file of its
/// board: not an attachment's, nor one no block shows. A copy takes those files alone.
/// Search engines are told not to index what the site's API answers, nor its files
/// unless the site lets them index its pages. The page of what is not the site's is the
/// site's page, missing (404).
#[tokio::test]
async fn a_site_serves_and_copies_only_the_files_it_shows() {
    let th = Setup::local_mode()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Assets").await;
    let upload = |name: &'static str| {
        let (owner, board) = (owner, &mine.board);
        async move { uploaded_id(&upload_in(owner, TEST_WORKSPACE_ID, board, name, b"bytes").await) }
    };
    let shown = upload("shown.png").await;
    let attached = upload("internal.pdf").await;
    let loose = upload("loose.txt").await;
    let image = json!({"type": "image", "attrs": {"fileId": shown}});
    let cards = format!("{TEST_WS}/boards/{}/cards", mine.board);
    let card = json!({"title": "Shows", "body": {"type": "doc", "content": [image]}});
    let card: Value = owner.post(&cards, &card).await.created_json();
    let card_id = card["id"].as_str().expect("a card");
    let attachment = json!({"fileId": attached});
    owner
        .post(&format!("{cards}/{card_id}/attachments"), &attachment)
        .await
        .check_created();
    let site = json!({"slug": "assets", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.board, site).await.check_ok();

    let anonymous = th.anonymous();
    let file = |id: &str| format!("/public/sites/assets/files/{id}");
    let served = anonymous.get(&file(&shown)).await;
    served.check_ok();
    assert_eq!(served.header("x-robots-tag"), "noindex, nofollow");
    for hidden in [&attached, &loose] {
        anonymous.get(&file(hidden)).await.check_not_found();
    }
    let shell = anonymous.get("/public/sites/assets").await;
    assert_eq!(shell.header("x-robots-tag"), "noindex, nofollow");
    let (status, _, _) = page_of(&th, &format!("/s/assets/{card_id}")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, html) = page_of(&th, &format!("/s/assets/{}", mine.page)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        html.contains("<title>Assets (its container)</title>"),
        "{html}"
    );
    let indexed = json!({"slug": "assets", "enabled": true, "allowTemplateClone": true,
        "allowIndexing": true});
    publish(owner, &mine.board, indexed).await.check_ok();
    assert_eq!(
        anonymous.get(&file(&shown)).await.header("x-robots-tag"),
        ""
    );
    let shell = anonymous.get("/public/sites/assets").await;
    assert_eq!(shell.header("x-robots-tag"), "noindex, nofollow");

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let copied = reader.post("/public/sites/assets/clone", &into).await;
    copied.check_created();
    let copy = copied.value()["container"]["id"]
        .as_str()
        .expect("a copy")
        .to_owned();
    let files = reader
        .get(&format!("/w/{}/containers/{copy}/files", theirs.id))
        .await;
    files.check_ok();
    assert!(files.text().contains("shown.png"), "{}", files.text());
    for left in ["internal.pdf", "loose.txt"] {
        assert!(!files.text().contains(left), "{left}: {}", files.text());
    }
    th.teardown().await;
}

/// A copy asked of an address is checked as a read of it is: one without a workspace is
/// refused before any site is looked up, and the copies of addresses that open nothing
/// count against the client's address, which every site's reads then hold back.
#[tokio::test]
async fn copies_of_addresses_that_open_nothing_count_against_the_client() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "open", "Guide").await;
    let site = json!({"slug": "guide", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    let reader = &th.client2;
    let nowhere = json!({"workspaceId": ""});
    for slug in ["guide", "no-such-site"] {
        let path = format!("/public/sites/{slug}/clone");
        reader.post(&path, &nowhere).await.check_bad_request();
    }
    let into = json!({"workspaceId": TEST_WORKSPACE_ID});
    for at in 0..fvoci_server::app::MAX_SHARED_READ_FAILURES {
        let path = format!("/public/sites/guess-{at}/clone");
        reader.post(&path, &into).await.check_not_found();
    }
    let held = reader.post("/public/sites/guide/clone", &into).await;
    held.check_status(StatusCode::TOO_MANY_REQUESTS);
    let read = th.anonymous().get("/public/sites/guide").await;
    read.check_status(StatusCode::TOO_MANY_REQUESTS);
    th.teardown().await;
}

/// A site shows its pages as accepted, and its copy holds them so: the text of a
/// suggested insertion nobody accepted is not there, a suggested deletion's is plain
/// text, and no mark of a suggestion or of an inline comment, nor its writer, its time
/// or its thread, reaches a reader or the copy, which takes none of the page's threads.
#[tokio::test]
async fn a_site_shows_and_copies_its_pages_as_accepted() {
    let th = Setup::local_mode()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let me = owner.me().await;
    let mine = made(owner, TEST_WS, "private", "Field guide").await;
    let (suggestion, thread) = reviewed(owner, &me.id, &mine.wiki, &mine.page).await;
    let site = json!({"slug": "field-guide", "enabled": true, "allowTemplateClone": true});
    publish(owner, &mine.wiki, site).await.check_ok();
    // The words of the page's paragraph, whichever nodes hold them.
    let said = |page: &Value| -> String {
        let nodes = page["body"]["content"][0]["content"].as_array();
        nodes
            .into_iter()
            .flatten()
            .filter_map(|node| node["text"].as_str())
            .collect()
    };
    let review = [
        suggestion.as_str(),
        thread.as_str(),
        me.id.as_str(),
        "1765000000000",
        "proposed",
        "marks",
    ];

    let page = th
        .anonymous()
        .get(&format!("/public/sites/field-guide/pages/{}", mine.page))
        .await;
    page.check_ok();
    assert_eq!(
        said(&page.value()),
        "kept withdrawn noted",
        "{}",
        page.text()
    );
    for gone in review {
        assert!(
            !page.text().contains(gone),
            "{gone} is shown: {}",
            page.text()
        );
    }

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let copied = reader.post("/public/sites/field-guide/clone", &into).await;
    copied.check_created();
    let copy = copied.value()["container"]["id"]
        .as_str()
        .expect("a copy")
        .to_owned();
    let at = format!("/w/{}", theirs.id);
    let tree = reader.get(&format!("{at}/wikis/{copy}/pages")).await;
    let page_id = tree.value()[0]["id"].as_str().expect("a page").to_owned();
    let page = reader
        .get(&format!("{at}/wikis/{copy}/pages/{page_id}"))
        .await;
    assert_eq!(
        said(&page.value()),
        "kept withdrawn noted",
        "{}",
        page.text()
    );
    for gone in review {
        assert!(
            !page.text().contains(gone),
            "{gone} is copied: {}",
            page.text()
        );
    }
    let copied_threads = reader
        .get(&format!("{at}/blocks/{page_id}/inline-threads"))
        .await;
    assert_eq!(
        copied_threads.value(),
        json!([]),
        "{}",
        copied_threads.text()
    );
    th.teardown().await;
}

/// Writes `owner`'s page `page` of `wiki` with a suggested insertion, a suggested deletion
/// (both by `me`) and the anchor of an inline thread started on it; gives the
/// suggestion's identifier and the thread's.
async fn reviewed(owner: &Client, me: &str, wiki: &str, page: &str) -> (String, String) {
    let threads = format!("{TEST_WS}/blocks/{page}/inline-threads");
    let thread = owner
        .post(&threads, &json!({"anchorQuote": "noted", "body": "a note"}))
        .await;
    thread.check_created();
    let thread = thread.value()["id"].as_str().expect("a thread").to_owned();
    let suggestion = fvoci_model::new_id();
    let meta = format!("{suggestion}|{me}|1765000000000");
    let marked = |text: &str, mark: Value| json!({"type": "text", "text": text, "marks": [mark]});
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "kept "},
        marked("proposed ", json!({"type": "suggestionInsert", "attrs": {"meta": meta}})),
        marked("withdrawn ", json!({"type": "suggestionDelete", "attrs": {"meta": meta}})),
        marked("noted", json!({"type": "inlineComment", "attrs": {"threadId": thread}})),
    ]}]});
    let path = format!("{TEST_WS}/wikis/{wiki}/pages/{page}");
    let read_at = owner.get(&path).await.value()["updatedAt"].clone();
    owner
        .patch(&path, &json!({"readAt": read_at, "body": body}))
        .await
        .check_ok();
    (suggestion, thread)
}

/// A board's site names no board a two-way relation of it is paired with (29N), as its
/// share link names none: the property stays a relation, without the other board or its
/// half. The site's copy keeps neither, nor the board's card ID prefix.
#[tokio::test]
async fn a_board_site_names_no_board_its_relations_are_paired_with() {
    let th = Setup::local_mode()
        .configure(open)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let shown = made(owner, TEST_WS, "private", "Roadmap").await;
    let hidden = made(owner, TEST_WS, "private", "Plans").await;
    let board = format!("{TEST_WS}/containers/{}", shown.board);
    owner
        .patch(&board, &json!({"cardIdPrefix": "ROAD"}))
        .await
        .check_ok();
    let pair = json!({"updatedCardProperties": [{
        "id": "plans", "name": "Plans", "type": "relation",
        "pairedBoardId": hidden.board, "pairedPropertyId": "roadmap",
    }]});
    owner.patch(&board, &pair).await.check_ok();
    let site = json!({"slug": "roadmap", "enabled": true, "allowTemplateClone": true});
    publish(owner, &shown.board, site).await.check_ok();

    let shell = th.anonymous().get("/public/sites/roadmap").await;
    shell.check_ok();
    assert!(!shell.text().contains(&hidden.board), "{}", shell.text());
    let properties = shell.value()["cardProperties"].clone();
    let plans = properties
        .as_array()
        .and_then(|all| all.iter().find(|one| one["id"] == json!("plans")))
        .expect("the relation is on the site")
        .clone();
    assert_eq!(plans["type"], json!("relation"), "{plans}");
    assert!(plans["pairedBoardId"].is_null(), "{plans}");
    assert!(plans["pairedPropertyId"].is_null(), "{plans}");

    let reader = &th.client2;
    let theirs: UserWorkspace = reader
        .post("/org", &json!({"name": "Readers"}))
        .await
        .created_json();
    let into = json!({"workspaceId": theirs.id});
    let copied = reader.post("/public/sites/roadmap/clone", &into).await;
    copied.check_created();
    let copy = copied.value()["container"].clone();
    assert!(copy["cardIdPrefix"].is_null(), "{copy}");
    assert!(!copy.to_string().contains(&hidden.board), "{copy}");
    th.teardown().await;
}

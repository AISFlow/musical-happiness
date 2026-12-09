//! A site's page against the blocks of body versions 9 and 10, as a reader without a
//! session gets it: a synced block names no source and shows nothing of it, an action
//! button has no step to take, a bookmark is what its writer stored, fetched on nobody's
//! request, and no cover or icon of anything but the site's own pages comes along.

use fvoci_model::new_id;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{Client, Setup, TEST_WS, TestServer};
use crate::fake_web::FakeWeb;
use crate::references::{Made, made};

/// Publishes `wiki` at `slug`, as its owner.
async fn publish(owner: &Client, wiki: &str, slug: &str) {
    owner
        .put(
            &format!("{TEST_WS}/containers/{wiki}/public-site"),
            &json!({"slug": slug, "enabled": true, "allowSearch": true}),
        )
        .await
        .check_ok();
}

/// Writes `blocks` after a paragraph as the body of `mine`'s page.
async fn page_holds(owner: &Client, mine: &Made, blocks: &[Value]) {
    let path = format!("{TEST_WS}/wikis/{}/pages/{}", mine.wiki, mine.page);
    let mut content = vec![json!({"type": "paragraph", "content": [
        {"type": "text", "text": "Public words"},
    ]})];
    content.extend(blocks.iter().cloned());
    let read_at = owner.get(&path).await.value()["updatedAt"].clone();
    owner
        .patch(
            &path,
            &json!({"readAt": read_at, "body": {"type": "doc", "content": content}}),
        )
        .await
        .check_ok();
}

/// Everything a reader without a session reads of the site `slug` and its page: the
/// site, the page, a search for `asked`, and the page as a browser asks for it.
async fn read_anonymously(th: &TestServer, slug: &str, page: &str, asked: &str) -> String {
    let anyone = th.anonymous();
    let mut read = String::new();
    for path in [
        format!("/public/sites/{slug}"),
        format!("/public/sites/{slug}/pages/{page}"),
        format!("/public/sites/{slug}/search?q={asked}"),
    ] {
        let answer = anyone.get(&path).await;
        answer.check_ok();
        read.push_str(&answer.text());
    }
    let shown =
        Client::send(anyone.raw_request(reqwest::Method::GET, &format!("/s/{slug}/{page}"))).await;
    read.push_str(&shown.text());
    read
}

/// The first node of `kind` in the body of the site's page, as a reader gets it.
async fn node_read(th: &TestServer, slug: &str, page: &str, kind: &str) -> Value {
    let read = th
        .anonymous()
        .get(&format!("/public/sites/{slug}/pages/{page}"))
        .await
        .value();
    read["body"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|node| node["type"] == kind)
        .cloned()
        .unwrap_or_else(|| panic!("no {kind} in {read}"))
}

/// A synced block whose source is a private wiki shows nothing of that source, nor
/// which block it is, and no route without a session reads a synced block.
#[tokio::test]
async fn a_site_shows_no_synced_block_of_a_private_source() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Synced guide").await;
    let elsewhere = made(owner, TEST_WS, "private", "Hidden source").await;
    let synced = owner
        .post(
            &format!("{TEST_WS}/synced-blocks"),
            &json!({
                "sourceContainerId": elsewhere.wiki,
                "title": "Private checklist",
                "bodyJson": {"type": "doc", "content": [{"type": "paragraph", "content": [
                    {"type": "text", "text": "SECRET-SOURCE-WORDS"},
                ]}]},
            }),
        )
        .await;
    synced.check_created();
    let synced = synced.value()["id"].as_str().expect("an id").to_owned();
    page_holds(
        owner,
        &mine,
        &[json!({"type": "syncedBlock", "attrs": {"id": synced}})],
    )
    .await;
    publish(owner, &mine.wiki, "synced-guide").await;

    let read = read_anonymously(&th, "synced-guide", &mine.page, "SECRET").await;
    for gone in ["SECRET-SOURCE-WORDS", "Private checklist", synced.as_str()] {
        assert!(!read.contains(gone), "{gone} is read: {read}");
    }
    let node = node_read(&th, "synced-guide", &mine.page, "syncedBlock").await;
    assert_eq!(node["attrs"]["id"], "", "{node}");
    let direct = th
        .anonymous()
        .get(&format!("{TEST_WS}/synced-blocks/{synced}"))
        .await;
    direct.check_status(StatusCode::UNAUTHORIZED);
    th.teardown().await;
}

/// An action button keeps its label and has no step to take: what it would do, and
/// on which board or page, is not told.
#[tokio::test]
async fn a_site_shows_an_action_button_that_does_nothing() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Button guide").await;
    let actions = json!([
        {"type": "insert_blocks", "placement": "below", "markdown": "ACTION-MARKDOWN"},
    ])
    .to_string();
    let button = json!({"type": "actionButton",
        "attrs": {"label": "Log a visit", "icon": "plus", "actionsJson": actions}});
    page_holds(owner, &mine, &[button]).await;
    publish(owner, &mine.wiki, "button-guide").await;

    let read = read_anonymously(&th, "button-guide", &mine.page, "ACTION").await;
    assert!(
        !read.contains("ACTION-MARKDOWN"),
        "the steps are read: {read}"
    );
    assert!(
        !read.contains("insert_blocks"),
        "the steps are read: {read}"
    );
    let node = node_read(&th, "button-guide", &mine.page, "actionButton").await;
    assert_eq!(node["attrs"]["actionsJson"], "", "{node}");
    assert_eq!(node["attrs"]["label"], "Log a visit", "{node}");
    th.teardown().await;
}

/// A bookmark is the card its writer stored: reading the site, searching it and opening
/// its page fetch nothing from the bookmarked address on the reader's behalf.
#[tokio::test]
async fn a_site_shows_a_bookmark_as_stored_and_fetches_nothing() {
    let web = FakeWeb::start().await;
    let th = Setup::local_mode()
        .configure(|config| config.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Bookmark guide").await;
    let url = web.at("/article");
    let attrs = json!({"url": url, "domain": "127.0.0.1", "title": "Stored title",
        "description": "Stored description"});
    page_holds(
        owner,
        &mine,
        &[json!({"type": "bookmarkCard", "attrs": attrs})],
    )
    .await;
    publish(owner, &mine.wiki, "bookmark-guide").await;

    let read = read_anonymously(&th, "bookmark-guide", &mine.page, "Stored").await;
    assert!(read.contains("Stored title"), "{read}");
    let node = node_read(&th, "bookmark-guide", &mine.page, "bookmarkCard").await;
    assert_eq!(node["attrs"], attrs, "{node}");
    assert_eq!(web.asked(), Vec::<String>::new(), "the address was fetched");
    let unfurl = th
        .anonymous()
        .post(&format!("{TEST_WS}/bookmarks/unfurl"), &json!({"url": url}))
        .await;
    unfurl.check_status(StatusCode::UNAUTHORIZED);
    assert_eq!(web.asked(), Vec::<String>::new(), "the address was fetched");
    th.teardown().await;
}

/// A site's page carries its own icon and no cover: neither the icon nor the cover of a
/// page elsewhere that its body names, nor any appearance, which no route without a
/// session reads.
#[tokio::test]
async fn a_site_shows_no_cover_nor_icon_of_anything_else() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let owner = &th.client;
    let mine = made(owner, TEST_WS, "private", "Covered guide").await;
    let elsewhere = made(owner, TEST_WS, "private", "Covered secret").await;
    let page_at = |made: &Made| format!("{TEST_WS}/wikis/{}/pages/{}", made.wiki, made.page);
    for (made, icon) in [(&mine, "📘"), (&elsewhere, "🔒")] {
        owner
            .patch(&page_at(made), &json!({"icon": icon}))
            .await
            .check_ok();
        owner
            .put(
                &format!("{TEST_WS}/appearances/block/{}", made.page),
                &json!({"icon": "🛑", "coverPreset": "ocean", "coverPosition": 17}),
            )
            .await
            .check_ok();
    }
    let reference = json!({"type": "paragraph", "content": [
        {"type": "reference", "attrs": {"id": elsewhere.page}},
    ]});
    page_holds(owner, &mine, &[reference]).await;
    publish(owner, &mine.wiki, "covered-guide").await;

    let read = read_anonymously(&th, "covered-guide", &mine.page, "Public").await;
    assert!(
        read.contains("📘"),
        "the page's own icon is not read: {read}"
    );
    let gone = [
        "🔒",
        "🛑",
        "Covered secret",
        &elsewhere.page,
        "coverPreset",
        "coverKind",
    ];
    for gone in gone {
        assert!(!read.contains(gone), "{gone} is read: {read}");
    }
    for target in [&mine.page, &elsewhere.page, &new_id()] {
        let appearance = th
            .anonymous()
            .get(&format!("{TEST_WS}/appearances/block/{target}/cover"))
            .await;
        appearance.check_status(StatusCode::UNAUTHORIZED);
    }
    th.teardown().await;
}

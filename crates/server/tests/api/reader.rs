//! The reader over HTTP: a page clipped from a site is kept once, as Markdown with
//! nothing of its markup; what is not public is refused before anything is sent to it,
//! and so is a redirect to it; feeds are read once and refreshed no sooner than they
//! may be; the items are listed a page at a time, by view, feed, tag and words.

mod marks;

use fvoci_model::reader::{
    ReaderFeed, ReaderFeedList, ReaderItemDetail, ReaderItemPage, ReaderRefresh, ReaderRefreshAll,
    ReaderRefreshOutcome,
};
use reqwest::StatusCode;
use serde_json::json;

use crate::common::{ApiResponse, Client, Setup, TEST_WS, TestServer};
use crate::fake_web::FakeWeb;

/// A server whose reader fetches from loopback addresses, and a site there.
pub(crate) async fn with_a_site() -> (TestServer, FakeWeb) {
    let site = FakeWeb::start().await;
    let ts = Setup::native()
        .configure(|config| config.webhooks.reader_allow_private_addresses = true)
        .start()
        .await
        .init_basic()
        .await;
    (ts, site)
}

pub(crate) async fn clip(client: &Client, url: &str) -> ApiResponse {
    client
        .post(&format!("{TEST_WS}/reader/clips"), &json!({"url": url}))
        .await
}

#[track_caller]
fn check_refused(response: &ApiResponse) {
    response.check_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        response.error_reason(),
        "reader_url_refused",
        "{}",
        response.text()
    );
}

#[tokio::test]
async fn a_clipped_page_is_kept_once_as_markdown_without_its_markup() {
    let (ts, site) = with_a_site().await;
    let response = clip(&ts.client, &site.at("/article/calm#top")).await;
    response.check_created();
    let kept: ReaderItemDetail = response.created_json();
    assert_eq!(kept.item.title, "calm");
    assert_eq!(kept.item.site_name, "Fake Web");
    assert_eq!(
        kept.item.url,
        site.at("/article/calm"),
        "without its fragment"
    );
    assert!(!kept.item.is_read && !kept.item.is_archived);
    let markdown = &kept.content_markdown;
    assert!(
        markdown.contains("A calm paragraph about calm"),
        "{markdown}"
    );
    assert!(
        markdown.contains("a trap."),
        "the link's words stay: {markdown}"
    );
    for gone in ["<", "javascript", "alert", "owned", "onclick", "Home"] {
        assert!(!markdown.contains(gone), "{gone} in {markdown}");
    }
    let again = clip(&ts.client2, &site.at("/article/calm")).await;
    again.check_ok();
    let same: ReaderItemDetail = again.ok_json();
    assert_eq!(
        same.item.id, kept.item.id,
        "the workspace keeps an address once"
    );
    assert_eq!(
        site.asked()
            .iter()
            .filter(|path| *path == "/article/calm")
            .count(),
        1,
        "a kept page is not fetched again"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn what_is_not_public_is_refused_before_anything_is_sent() {
    let site = FakeWeb::start().await;
    let ts = Setup::native().start().await.init_basic().await;
    for url in [
        site.at("/article/loopback"),
        "https://127.0.0.1/".to_owned(),
        "https://localhost/".to_owned(),
        "http://10.0.0.1/".to_owned(),
        "https://192.168.1.1/".to_owned(),
        "https://169.254.169.254/latest/meta-data/".to_owned(),
        "https://[::1]/".to_owned(),
        "https://[::ffff:127.0.0.1]/".to_owned(),
        "https://2130706433/".to_owned(),
        "https://0x7f.0.0.1/".to_owned(),
        "https://user:secret@example.com/".to_owned(),
        "ftp://example.com/".to_owned(),
        "javascript:alert(1)".to_owned(),
    ] {
        check_refused(&clip(&ts.client, &url).await);
        let feed = ts
            .client
            .post(&format!("{TEST_WS}/reader/feeds"), &json!({"url": url}))
            .await;
        check_refused(&feed);
    }
    assert!(
        site.asked().is_empty(),
        "nothing reached the site: {:?}",
        site.asked()
    );
    ts.teardown().await;
}

#[tokio::test]
async fn a_redirect_to_what_is_refused_is_not_followed() {
    let (ts, site) = with_a_site().await;
    check_refused(&clip(&ts.client, &site.at("/to-credentials")).await);
    assert!(
        !site.asked().contains(&"/article/x".to_owned()),
        "the target is never asked"
    );
    let missing = clip(&ts.client, &site.at("/missing")).await;
    missing.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(missing.error_reason(), "reader_fetch_failed");
    let image = clip(&ts.client, &site.at("/image.png")).await;
    image.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    let items: ReaderItemPage = ts
        .client
        .get(&format!("{TEST_WS}/reader/items?view=all"))
        .await
        .ok_json();
    assert!(items.items.is_empty(), "nothing was kept");
    ts.teardown().await;
}

#[tokio::test]
async fn a_feed_is_read_once_and_refreshed_no_sooner_than_it_may_be() {
    let (ts, site) = with_a_site().await;
    let at = format!("{TEST_WS}/reader/feeds");
    let created = ts
        .client
        .post(&at, &json!({"url": site.at("/feed.xml"), "folder": "News"}))
        .await;
    created.check_created();
    let feed: ReaderFeed = created.created_json();
    assert_eq!(
        (feed.title.as_str(), feed.folder.as_str(), feed.unread_count),
        ("Fake Feed", "News", 3)
    );
    let again = ts
        .client2
        .post(&at, &json!({"url": site.at("/feed.xml")}))
        .await;
    again.check_ok();
    let list: ReaderFeedList = ts.client.get(&at).await.ok_json();
    assert_eq!(list.feeds.len(), 1);
    assert_eq!((list.counts.inbox, list.counts.inbox_unread), (3, 3));
    let items: ReaderItemPage = ts
        .client
        .get(&format!("{TEST_WS}/reader/items?feedId={}", feed.id))
        .await
        .ok_json();
    let titles: Vec<&str> = items.items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Entry 3", "Entry 2", "Entry 1"]);
    let refresh = format!("{at}/{}/refresh", feed.id);
    let cooling: ReaderRefresh = ts.client.post(&refresh, &json!({})).await.ok_json();
    assert_eq!(
        (cooling.outcome, cooling.added),
        (ReaderRefreshOutcome::CoolingDown, 0)
    );
    let forced = ts
        .client
        .post(&format!("{refresh}?force=true"), &json!({}))
        .await;
    forced.check_status(StatusCode::TOO_MANY_REQUESTS);
    let all: ReaderRefreshAll = ts
        .client
        .post(&format!("{TEST_WS}/reader/refresh"), &json!({}))
        .await
        .ok_json();
    assert_eq!(
        (all.refreshed.len(), all.remaining),
        (0, 0),
        "nothing is due yet"
    );
    let feed_fetches = site
        .asked()
        .iter()
        .filter(|path| *path == "/feed.xml")
        .count();
    assert_eq!(feed_fetches, 1, "the feed was read once");
    ts.client
        .patch(
            &format!("{at}/{}", feed.id),
            &json!({"title": "Renamed", "folder": ""}),
        )
        .await
        .check_ok();
    ts.client2
        .delete(&format!("{at}/{}", feed.id))
        .await
        .check_forbidden();
    ts.client
        .delete(&format!("{at}/{}", feed.id))
        .await
        .check_no_content();
    let kept: ReaderItemPage = ts
        .client
        .get(&format!("{TEST_WS}/reader/items"))
        .await
        .ok_json();
    assert_eq!(kept.items.len(), 3, "the entries stay");
    ts.teardown().await;
}

#[tokio::test]
async fn the_items_are_listed_a_page_at_a_time_by_view_tag_and_words() {
    let (ts, site) = with_a_site().await;
    let mut ids = Vec::new();
    for name in ["alpha", "bravo", "charlie", "delta"] {
        let kept: ReaderItemDetail = clip(&ts.client, &site.at(&format!("/article/{name}")))
            .await
            .created_json();
        ids.push(kept.item.id);
    }
    let list = |query: &str| {
        let path = format!("{TEST_WS}/reader/items?{query}");
        let client = &ts.client;
        async move { client.get(&path).await }
    };
    let first: ReaderItemPage = list("limit=3").await.ok_json();
    assert_eq!(first.items.len(), 3);
    let cursor = first.next_cursor.expect("a next page");
    let rest: ReaderItemPage = list(&format!("limit=3&cursor={cursor}")).await.ok_json();
    assert_eq!(rest.items.len(), 1);
    assert_eq!(rest.next_cursor, None);
    let mut seen: Vec<String> = first
        .items
        .iter()
        .chain(&rest.items)
        .map(|item| item.id.clone())
        .collect();
    seen.sort();
    ids.sort();
    assert_eq!(seen, ids, "every item once");
    let item = |id: &str| format!("{TEST_WS}/reader/items/{id}");
    ts.client
        .patch(
            &item(&ids[0]),
            &json!({"isStarred": true, "tags": ["calm", "calm", " "]}),
        )
        .await
        .check_ok();
    ts.client2
        .patch(&item(&ids[1]), &json!({"isArchived": true, "isRead": true}))
        .await
        .check_ok();
    let count = |page: ReaderItemPage| page.items.len();
    assert_eq!(count(list("view=starred").await.ok_json()), 1);
    assert_eq!(count(list("view=archive").await.ok_json()), 1);
    assert_eq!(
        count(list("").await.ok_json()),
        3,
        "the inbox is what is not archived"
    );
    assert_eq!(count(list("view=all&unread=true").await.ok_json()), 3);
    assert_eq!(count(list("tag=calm").await.ok_json()), 1);
    assert_eq!(
        count(list("view=all&q=CHARLIE%20paragraph").await.ok_json()),
        1
    );
    assert_eq!(
        count(list("view=all&q=paragraph%20nowhere").await.ok_json()),
        0
    );
    for query in [
        "view=bogus",
        "limit=0",
        "limit=101",
        "cursor=nope",
        "unread=yes",
        "feedId=x",
        "q=a%20b%20c%20d%20e%20f%20g%20h%20i",
        "extra=1",
    ] {
        list(query).await.check_status(StatusCode::BAD_REQUEST);
    }
    ts.client
        .get(&item(crate::common::UNKNOWN_ID))
        .await
        .check_not_found();
    ts.teardown().await;
}

#[tokio::test]
async fn batch_refresh_skips_deleted_feed_and_charges_rate_limit_per_feed() {
    let (ts, site) = with_a_site().await;
    let at = format!("{TEST_WS}/reader/feeds");
    let t0 = 1_790_000_000_000_i64;
    let cooldown = fvoci_model::reader::REFRESH_COOLDOWN_MS;
    ts.app.set_schedule_now_millis(Some(t0));

    let f1: ReaderFeed = ts
        .client
        .post(&at, &json!({"url": site.at("/feed-1.xml")}))
        .await
        .created_json();
    let f2: ReaderFeed = ts
        .client
        .post(&at, &json!({"url": site.at("/slow-feed.xml")}))
        .await
        .created_json();

    // Advance past cooldown so both feeds are due, then delete f2 mid-refresh.
    ts.app.set_schedule_now_millis(Some(t0 + cooldown + 1_000));
    let refresh_url = format!("{TEST_WS}/reader/refresh");
    let delete_url = format!("{at}/{}", f2.id);
    let empty = json!({});
    let (batch_res, del_res) = tokio::join!(ts.client2.post(&refresh_url, &empty), async {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        ts.client.delete(&delete_url).await
    });
    del_res.check_no_content();
    batch_res.check_ok();
    let batch: ReaderRefreshAll = batch_res.ok_json();
    assert_eq!(batch.refreshed.len(), 1, "surviving feed refreshed");
    assert_eq!(batch.refreshed[0].feed.id, f1.id);
    assert_eq!(batch.remaining, 0);

    // Subscribe 4 more feeds so 5 total are due (client2 has spent 2 tokens so far, 8 left).
    for n in 2..=5 {
        ts.client
            .post(&at, &json!({"url": site.at(&format!("/feed-{n}.xml"))}))
            .await
            .check_created();
    }
    ts.app
        .set_schedule_now_millis(Some(t0 + 2 * (cooldown + 1_000)));
    let first: ReaderRefreshAll = ts.client2.post(&refresh_url, &json!({})).await.ok_json();
    assert_eq!(first.refreshed.len(), 5, "5 feeds take 5 tokens (3 left)");

    ts.app
        .set_schedule_now_millis(Some(t0 + 3 * (cooldown + 1_000)));
    let second: ReaderRefreshAll = ts.client2.post(&refresh_url, &json!({})).await.ok_json();
    assert_eq!(
        (second.refreshed.len(), second.remaining),
        (3, 2),
        "only 3 remaining burst tokens fit; 2 due feeds remain"
    );

    let limited = ts.client2.post(&refresh_url, &json!({})).await;
    limited.check_status(StatusCode::TOO_MANY_REQUESTS);
    ts.teardown().await;
}

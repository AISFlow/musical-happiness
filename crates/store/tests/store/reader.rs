//! The reader of a workspace in the store: clips kept once by address, the list by
//! keyset with its views, tags, feed and search, feeds and the cooldown of their
//! refresh, highlights changed by their author alone, the FSRS card of a highlight made
//! once, the bounds, account erasure and the removal of a workspace.

use fvoci_model::fsrs::{FsrsCardKind, FsrsSourceAnchor, FsrsSourceKind, NewFsrsCard};
use fvoci_model::reader::{
    FeedFetched, FeedRead, HighlightColor, ItemChange, NewHighlight, NewReaderItem,
    ReaderItemCursor, ReaderItemFilter, ReaderView,
};
use fvoci_store::Store;

use crate::common::{self, TestStore};

pub(crate) const T0: i64 = 1_790_000_000_000;
const COOLDOWN: i64 = 15 * 60 * 1000;

/// Seeds a feed with an entry, a clip, a highlight of it and the FSRS card made of the
/// highlight, of `user_id` in the workspace: `tenancy_tables` asks that every reader
/// table keeps to its organization. Each call keeps addresses of its own.
pub(crate) async fn seed_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    let feed_url = format!("https://feeds.example/{user_id}.xml");
    let entry = page(&format!("https://feeds.example/{user_id}/1"), "an entry");
    store
        .subscribe_reader_feed(
            (workspace_id, user_id),
            (&feed_url, ""),
            (&fetched("a feed"), &[entry]),
            T0,
        )
        .await
        .expect("a feed is subscribed to");
    let clip = page(&format!("https://pages.example/{user_id}"), "a page");
    let clipped = store
        .save_reader_clip((workspace_id, user_id), &clip, T0)
        .await
        .expect("a page is kept");
    let item_id = clipped.item.item.id;
    let highlight = store
        .add_reader_highlight((workspace_id, &item_id, user_id), &marked(0, 4), T0)
        .await
        .expect("a passage is marked");
    store
        .make_reader_highlight_card(
            (workspace_id, &item_id, &highlight.id),
            user_id,
            &card_of(&item_id, &highlight.id),
            T0,
        )
        .await
        .expect("a card is made of it");
}

pub(crate) fn page(url: &str, title: &str) -> NewReaderItem {
    NewReaderItem {
        url: url.to_owned(),
        canonical_url: url.to_owned(),
        title: title.to_owned(),
        excerpt: format!("about {title}"),
        content_markdown: format!("# {title}\n\nThe text of {title}."),
        reading_minutes: 1,
        ..NewReaderItem::default()
    }
}

pub(crate) fn fetched(title: &str) -> FeedFetched {
    FeedFetched {
        title: title.to_owned(),
        site_url: "https://feeds.example/".to_owned(),
        etag: "\"v1\"".to_owned(),
        last_modified: String::new(),
    }
}

pub(crate) fn marked(start: u32, end: u32) -> NewHighlight {
    NewHighlight {
        quote_text: "The text".to_owned(),
        note: String::new(),
        color: HighlightColor::Yellow,
        start_offset: start,
        end_offset: end,
    }
}

pub(crate) fn card_of(item_id: &str, highlight_id: &str) -> NewFsrsCard {
    NewFsrsCard {
        deck_container_id: None,
        card_kind: FsrsCardKind::Qa,
        front: "a page".to_owned(),
        back: "The text".to_owned(),
        cloze_index: 1,
        tags: Vec::new(),
        source: Some(FsrsSourceAnchor {
            kind: FsrsSourceKind::Reader,
            container_id: None,
            target_id: item_id.to_owned(),
            page_number: None,
            section_anchor: format!("hl-{highlight_id}"),
            quote: "The text".to_owned(),
        }),
    }
}

pub(crate) fn filter(view: ReaderView) -> ReaderItemFilter {
    ReaderItemFilter {
        view,
        feed_id: None,
        tag: None,
        words: Vec::new(),
        unread_only: false,
        cursor: None,
        limit: 30,
    }
}

pub(crate) async fn titles(test: &TestStore, filter: &ReaderItemFilter) -> Vec<String> {
    let page = test
        .reader_items(&test.workspace_id, filter)
        .await
        .expect("listed")
        .expect("in time");
    page.items.into_iter().map(|item| item.title).collect()
}

pub(crate) async fn clip(test: &TestStore, user_id: &str, item: &NewReaderItem, at: i64) -> String {
    test.save_reader_clip((&test.workspace_id, user_id), item, at)
        .await
        .expect("kept")
        .item
        .item
        .id
}

#[tokio::test]
async fn a_page_is_kept_once_and_listed_newest_first_by_keyset() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let a = clip(&test, &alice, &page("https://a.example/", "alpha"), T0).await;
    let again = test
        .save_reader_clip(
            (&test.workspace_id, &alice),
            &page("https://a.example/", "x"),
            T0 + 1,
        )
        .await
        .expect("answered");
    assert!(
        !again.created,
        "a page of an address kept is not kept again"
    );
    assert_eq!(
        (again.item.item.id.as_str(), again.item.item.title.as_str()),
        (a.as_str(), "alpha")
    );
    let (b, c) = two_more(&test, &alice).await;

    let mut first = filter(ReaderView::Inbox);
    first.limit = 2;
    let page_one = test
        .reader_items(&test.workspace_id, &first)
        .await
        .expect("listed")
        .expect("in time");
    let order: Vec<&str> = page_one.items.iter().map(|item| item.id.as_str()).collect();
    let (later, earlier) = if c > b { (&c, &b) } else { (&b, &c) };
    assert_eq!(
        order,
        [later.as_str(), earlier.as_str()],
        "the newest first, ties by id"
    );
    let cursor = page_one.next_cursor.expect("a next page");
    first.cursor = ReaderItemCursor::parse(&cursor);
    let page_two = test
        .reader_items(&test.workspace_id, &first)
        .await
        .expect("listed")
        .expect("in time");
    assert_eq!(
        page_two
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        [a.as_str()]
    );
    assert_eq!(page_two.next_cursor, None, "the last page");
    test.delete_reader_item(&test.workspace_id, &a)
        .await
        .expect("deleted");
    let gone = test
        .delete_reader_item(&test.workspace_id, &a)
        .await
        .expect_err("gone");
    assert!(gone.is_not_found(), "{gone:?}");
    test.teardown().await;
}

/// Two pages of the same moment: one tagged `rust`, one whose text is in Korean.
async fn two_more(test: &TestStore, user_id: &str) -> (String, String) {
    let mut tagged = page("https://b.example/", "Rust beta");
    tagged.tags = vec!["rust".to_owned()];
    let b = clip(test, user_id, &tagged, T0 + 10).await;
    let mut korean = page("https://c.example/", "gamma");
    "한글 문서의 본문".clone_into(&mut korean.content_markdown);
    let c = clip(test, user_id, &korean, T0 + 10).await;
    (b, c)
}

#[tokio::test]
async fn the_list_is_asked_by_view_tag_words_and_marks() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    clip(&test, &alice, &page("https://a.example/", "alpha"), T0).await;
    let (b, c) = two_more(&test, &alice).await;
    let mut by_tag = filter(ReaderView::All);
    by_tag.tag = Some("rust".to_owned());
    assert_eq!(titles(&test, &by_tag).await, ["Rust beta"]);
    let mut search = filter(ReaderView::All);
    search.words = vec!["rUsT".to_owned()];
    assert_eq!(
        titles(&test, &search).await,
        ["Rust beta"],
        "ASCII in either case"
    );
    let decomposed: String = unicode_normalization::UnicodeNormalization::nfd("한글").collect();
    search.words = vec![decomposed];
    assert_eq!(
        titles(&test, &search).await,
        ["gamma"],
        "a word decomposed finds it composed"
    );
    search.words = vec!["%".to_owned()];
    assert!(
        titles(&test, &search).await.is_empty(),
        "a word is no pattern"
    );

    let star = ItemChange {
        is_starred: Some(true),
        is_read: Some(true),
        ..ItemChange::default()
    };
    test.patch_reader_item((&test.workspace_id, &b), &star, T0 + 20)
        .await
        .expect("starred");
    let archive = ItemChange {
        is_archived: Some(true),
        ..ItemChange::default()
    };
    test.patch_reader_item((&test.workspace_id, &c), &archive, T0 + 20)
        .await
        .expect("archived");
    assert_eq!(
        titles(&test, &filter(ReaderView::Starred)).await,
        ["Rust beta"]
    );
    assert_eq!(titles(&test, &filter(ReaderView::Archive)).await, ["gamma"]);
    assert_eq!(
        titles(&test, &filter(ReaderView::Inbox)).await,
        ["Rust beta", "alpha"]
    );
    let mut unread = filter(ReaderView::Inbox);
    unread.unread_only = true;
    assert_eq!(titles(&test, &unread).await, ["alpha"]);
    let counts = test
        .reader_feed_list(&test.workspace_id)
        .await
        .expect("listed")
        .counts;
    assert_eq!(
        (
            counts.inbox_unread,
            counts.inbox,
            counts.starred,
            counts.archived,
            counts.total
        ),
        (1, 2, 1, 1, 3)
    );
    test.teardown().await;
}

#[tokio::test]
async fn a_feed_is_subscribed_once_and_refreshed_after_its_cooldown() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice").await;
    common::works_in(&test, &test.workspace_id, &alice).await;
    let ws = test.workspace_id.as_str();
    let entries = [
        page("https://f.example/3", "three"),
        page("https://f.example/2", "two"),
    ];
    let url = "https://f.example/feed.xml";
    let subscribed = test
        .subscribe_reader_feed((ws, &alice), (url, "news"), (&fetched("F"), &entries), T0)
        .await
        .expect("subscribed");
    assert!(subscribed.created);
    assert_eq!((subscribed.added, subscribed.feed.unread_count), (2, 2));
    let feed_id = subscribed.feed.id.clone();
    let mut of_feed = filter(ReaderView::All);
    of_feed.feed_id = Some(feed_id.clone());
    assert_eq!(
        titles(&test, &of_feed).await,
        ["three", "two"],
        "the newest entry first"
    );
    let again = test
        .subscribe_reader_feed((ws, &alice), (url, ""), (&fetched("F"), &entries), T0 + 1)
        .await
        .expect("answered");
    assert_eq!(
        (again.created, again.added, again.feed.id.as_str()),
        (false, 0, feed_id.as_str())
    );

    let claim = async |at: i64| {
        test.claim_reader_feed_refresh((ws, &feed_id), COOLDOWN, at)
            .await
            .expect("asked")
    };
    assert!(claim(T0 + 1_000).await.is_none(), "it was read just now");
    assert_eq!(
        test.due_reader_feeds(ws, (COOLDOWN, T0 + 1_000), 10)
            .await
            .expect("due")
            .1,
        0
    );
    let due = test
        .due_reader_feeds(ws, (COOLDOWN, T0 + COOLDOWN), 10)
        .await
        .expect("due");
    assert_eq!(due, (vec![feed_id.clone()], 1));
    let state = claim(T0 + COOLDOWN).await.expect("its cooldown is over");
    assert_eq!(state.etag, "\"v1\"", "the validators of its last answer");
    assert!(
        claim(T0 + COOLDOWN).await.is_none(),
        "one refresh at a time"
    );

    let newer = [
        page("https://f.example/4", "four"),
        page("https://f.example/3", "three"),
    ];
    let read = FeedRead::Fetched(fetched("F"), newer.to_vec());
    let (feed, added) = test
        .finish_reader_feed_refresh((ws, &feed_id), &read, T0 + COOLDOWN)
        .await
        .expect("written");
    assert_eq!(
        (added, feed.unread_count, feed.last_error.as_str()),
        (1, 3, "")
    );
    let failed = FeedRead::Failed("timeout");
    let (feed, _) = test
        .finish_reader_feed_refresh((ws, &feed_id), &failed, T0 + COOLDOWN)
        .await
        .expect("written");
    assert_eq!(feed.last_error, "timeout");
    let renamed = test
        .patch_reader_feed((ws, &feed_id), (Some("Renamed"), Some("")), T0 + COOLDOWN)
        .await
        .expect("renamed");
    assert_eq!(
        (renamed.title.as_str(), renamed.folder.as_str()),
        ("Renamed", "")
    );

    test.delete_reader_feed(ws, &feed_id)
        .await
        .expect("unsubscribed");
    let items = titles(&test, &filter(ReaderView::All)).await;
    assert_eq!(
        items,
        ["four", "three", "two"],
        "its entries stay, of no feed"
    );
    test.teardown().await;
}

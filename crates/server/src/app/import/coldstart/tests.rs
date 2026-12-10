//! The bounds of the cold-start importers, each a test: the depth a file's folders are
//! read to, the entries and the bytes of time a file is read for, what an entry that
//! cannot be kept costs (itself alone), and what each export's columns become.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fvoci_model::reader::{FOLDER_MAX_CHARS, IMPORT_MAX_BOOKMARKS, plain_line};

use super::bookmarks;
use super::drafts::noted;
use super::gmaps::{self, MOST_NESTING, NotPlaces, catalog_title, nests_within};
use super::opml::{self, MOST_FEEDS, NotOpml};
use super::{
    ColdStartWarningCode, MOST_FOLDER_DEPTH, READING_TIME, bookmark_rows, reader_address, saved_at,
};
use crate::egress::Addresses;

const PUBLIC: Addresses = Addresses::PublicOnly;

/// A deadline no test reaches: for a test of another bound than the reading time.
fn unhurried() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

fn codes(warnings: &[super::ColdStartWarning]) -> Vec<ColdStartWarningCode> {
    warnings.iter().map(|warning| warning.code).collect()
}

#[test]
fn an_opml_file_that_declares_a_document_type_is_refused_and_no_entity_is_expanded() {
    let xxe = br#"<?xml version="1.0"?>
<!DOCTYPE opml [<!ENTITY secret SYSTEM "file:///etc/passwd">]>
<opml version="2.0"><body><outline text="&secret;" xmlUrl="https://example.com/feed"/></body></opml>"#;
    assert_eq!(opml::read(xxe).map(|_| ()), Err(NotOpml::DocumentType));
    let html = b"<html><body><outline xmlUrl=\"https://example.com/feed\"/></body></html>";
    assert_eq!(opml::read(html).map(|_| ()), Err(NotOpml::Root));
    assert_eq!(
        opml::read(b"not xml at all <").map(|_| ()),
        Err(NotOpml::Malformed)
    );
}

#[test]
fn a_feed_is_filed_in_the_outlines_around_it() {
    let file = br#"<?xml version="1.0" encoding="UTF-8"?>
<opml version="1.0"><head><title>Feedly</title></head><body>
  <outline text="Tech" title="Tech">
    <outline text="Rust">
      <outline type="rss" text="This Week in Rust" xmlUrl="https://this-week-in-rust.org/rss.xml"/>
    </outline>
    <outline type="rss" title="Hacker News" text="HN" xmlurl="https://news.ycombinator.com/rss"/>
  </outline>
  <outline type="rss" text="" xmlUrl="https://blog.example.com/atom.xml"/>
</body></opml>"#;
    let read = opml::read(file).expect("an OPML file");
    let filed: Vec<(&str, &str, &str)> = read
        .feeds
        .iter()
        .map(|feed| (feed.url.as_str(), feed.title.as_str(), feed.folder.as_str()))
        .collect();
    assert_eq!(
        filed,
        [
            (
                "https://this-week-in-rust.org/rss.xml",
                "This Week in Rust",
                "Tech / Rust"
            ),
            ("https://news.ycombinator.com/rss", "Hacker News", "Tech"),
            ("https://blog.example.com/atom.xml", "", ""),
        ]
    );
    assert!(
        read.report.warnings.is_empty(),
        "{:?}",
        read.report.warnings
    );
}

#[test]
fn outlines_nested_a_hundred_thousand_deep_are_counted_not_held_or_recursed() {
    let depth = 100_000;
    let mut file = String::from("<opml><body>");
    for level in 0..depth {
        write!(file, "<outline text=\"f{level}\">").expect("a String takes any text");
    }
    file.push_str("<outline xmlUrl=\"https://example.com/deep.xml\"/>");
    file.push_str(&"</outline>".repeat(depth));
    file.push_str("<outline xmlUrl=\"https://example.com/shallow.xml\"/></body></opml>");
    // Read without the deadline, which a slow machine may reach first: the depth is measured.
    let read = opml::read_until(file.as_bytes(), unhurried()).expect("a deep OPML file is read");
    assert_eq!(read.feeds.len(), 2, "both feeds are read");
    let deep = &read.feeds[0];
    assert!(deep.folder.starts_with("f0 / f1 / f2"), "{}", deep.folder);
    assert!(
        deep.folder.chars().count() <= 60,
        "a folder is one line of 60: {}",
        deep.folder
    );
    assert_eq!(
        read.feeds[1].folder, "",
        "the stack is empty again after the deep one"
    );
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::TooDeep]
    );
    assert_eq!(MOST_FOLDER_DEPTH, 16);
}

#[test]
fn an_unreadable_outline_is_skipped_and_the_rest_are_read() {
    let mut file =
        b"<opml><body><outline xmlUrl=\"https://example.com/a\" text=\"bad \xFF\xFE\"/>".to_vec();
    file.extend_from_slice(b"<outline xmlUrl=\"https://example.com/b&#0;\"/>");
    file.extend_from_slice(b"<outline xmlUrl=\"https://example.com/c\" text=\"&nope;\"/>");
    file.extend_from_slice(
        b"<outline xmlUrl=\"https://example.com/d\" text=\"fine\"/></body></opml>",
    );
    let read = opml::read(&file).expect("the file is read past its bad outlines");
    let urls: Vec<&str> = read.feeds.iter().map(|feed| feed.url.as_str()).collect();
    assert_eq!(urls, ["https://example.com/d"]);
    assert_eq!(read.report.skipped, 3);
    assert!(
        codes(&read.report.warnings)
            .iter()
            .all(|code| *code == ColdStartWarningCode::Unreadable)
    );
}

#[test]
fn feeds_past_a_thousand_are_counted_not_read() {
    let mut file = String::from("<opml><body>");
    for index in 0..=MOST_FEEDS {
        write!(
            file,
            "<outline xmlUrl=\"https://example.com/{index}.xml\"/>"
        )
        .expect("a String takes any text");
    }
    file.push_str("</body></opml>");
    let read = opml::read_until(file.as_bytes(), unhurried()).expect("a long OPML file");
    assert_eq!(read.feeds.len(), MOST_FEEDS);
    assert_eq!(read.report.skipped, 1, "the one past them is counted");
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::LeftOut]
    );
}

#[test]
fn an_address_is_checked_as_the_reader_checks_one_before_anything_is_sent() {
    for raw in [
        "https://127.0.0.1/feed",
        "http://10.0.0.1/rss",
        "https://169.254.169.254/latest/meta-data/",
        "https://[::1]/",
        "https://user:pass@example.com/",
        "ftp://example.com/feed",
        "javascript:alert(1)",
        "file:///etc/passwd",
    ] {
        assert_eq!(
            reader_address(raw, PUBLIC).map(|_| ()),
            Err(ColdStartWarningCode::RefusedAddress),
            "{raw}"
        );
    }
    assert_eq!(
        reader_address("not a url", PUBLIC).map(|_| ()),
        Err(ColdStartWarningCode::NoAddress)
    );
    let long = format!("https://example.com/{}", "a".repeat(3000));
    assert_eq!(
        reader_address(&long, PUBLIC).map(|_| ()),
        Err(ColdStartWarningCode::TooLong)
    );
    let kept = reader_address("http://example.com/feed#top", PUBLIC).expect("public");
    assert_eq!(
        kept.as_str(),
        "https://example.com/feed",
        "as a clip keeps it"
    );
}

/// A browser's export: the toolbar, a folder in it, a note, tags and a time.
const NETSCAPE: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1700000000" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><H3>Read Later</H3>
        <DD>A folder's description, not a bookmark's note
        <DL><p>
            <DT><A HREF="http://example.com/a" ADD_DATE="1700000123" TAGS="rust,async">A &amp; B</A>
            <DD>Why I kept it: <b>bold</b> & *stars*
            <DT><A HREF="https://example.com/b" ADD_DATE="1700000456000000"></A>
        </DL><p>
        <DT><A HREF="https://192.168.0.1/router">Router</A>
    </DL><p>
    <DT><A HREF="https://example.com/a">Again</A>
</DL><p>"#;

#[test]
fn a_browser_export_files_each_bookmark_under_its_folders_with_its_note() {
    let read = bookmarks::read(NETSCAPE.as_bytes(), PUBLIC).expect("a bookmarks export");
    let kept = &read.bookmarks;
    assert_eq!(kept.len(), 3, "{kept:?}");
    // The address named again goes on to the store, which keeps the first it is given.
    assert_eq!(
        (kept[2].item.url.as_str(), kept[2].item.title.as_str()),
        ("https://example.com/a", "Again")
    );
    let first = &kept[0];
    assert_eq!(
        first.item.url, "https://example.com/a",
        "read as the reader fetches it"
    );
    assert_eq!(first.item.title, "A & B");
    assert_eq!(
        first.item.tags,
        ["rust", "async", "Read-Later"],
        "the toolbar is no tag"
    );
    assert_eq!(first.saved_at, Some(1_700_000_123_000));
    assert_eq!(first.item.excerpt, "Why I kept it: bold & *stars*");
    assert_eq!(
        first.item.content_markdown,
        "Why I kept it: bold \\& \\*stars\\*"
    );
    assert!(first.item.canonical_url.is_empty(), "no page was read");
    let second = &kept[1];
    assert_eq!(
        second.item.title, "example.com",
        "the host where the export names none"
    );
    assert_eq!(
        second.saved_at,
        Some(1_700_000_456_000),
        "microseconds read as such"
    );
    assert!(
        second.item.excerpt.is_empty(),
        "the folder's description is no note"
    );
    assert_eq!(read.report.skipped, 1, "the router's address is not public");
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::RefusedAddress]
    );
}

#[test]
fn pocket_html_files_its_archive_as_archived() {
    let pocket = r#"<!DOCTYPE html><html><body>
<h1>Unread</h1><ul><li><a href="https://example.com/new" time_added="1600000000" tags="go,tools">New</a></li></ul>
<h1>Read Archive</h1><ul><li><a href="https://example.com/old" time_added="1500000000" tags="">Old</a></li></ul>
</body></html>"#;
    let read = bookmarks::read(pocket.as_bytes(), PUBLIC).expect("a bookmarks export");
    let states: Vec<(&str, bool, &[String])> = read
        .bookmarks
        .iter()
        .map(|kept| {
            (
                kept.item.title.as_str(),
                kept.is_archived,
                kept.item.tags.as_slice(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("New", false, &["go".to_owned(), "tools".to_owned()][..]),
            ("Old", true, &[][..]),
        ]
    );
}

#[test]
fn folders_nested_a_hundred_thousand_deep_are_counted_not_held() {
    let depth = 100_000;
    let mut file = String::new();
    for level in 0..depth {
        write!(file, "<DT><H3>f{level}</H3><DL><p>").expect("a String takes any text");
    }
    file.push_str("<DT><A HREF=\"https://example.com/deep\">Deep</A>");
    file.push_str(&"</DL><p>".repeat(depth));
    file.push_str("<DT><A HREF=\"https://example.com/top\">Top</A>");
    // Read without the deadline, which a slow machine may reach first: the depth is measured.
    let read =
        bookmarks::read_until(file.as_bytes(), PUBLIC, unhurried()).expect("a bookmarks export");
    assert_eq!(read.bookmarks.len(), 2);
    let deep = &read.bookmarks[0].item.tags;
    assert_eq!(deep.len(), 10, "at most 10 tags: {deep:?}");
    assert_eq!(deep[0], "f15", "the innermost folder kept is the 16th");
    assert!(
        read.bookmarks[1].item.tags.is_empty(),
        "the stack is empty again"
    );
    assert!(codes(&read.report.warnings).contains(&ColdStartWarningCode::TooDeep));
}

#[test]
fn a_bookmark_holding_nul_or_bytes_that_are_not_utf8_costs_itself_alone() {
    let mut file = b"<DT><A HREF=\"https://example.com/nul\">x\0y</A>".to_vec();
    file.extend_from_slice(b"<DT><A HREF=\"https://example.com/bytes\">caf\xE9</A>");
    file.extend_from_slice(b"<DT><A HREF=\"https://example.com/fine\">fine</A>");
    let read = bookmarks::read(&file, PUBLIC).expect("a bookmarks export");
    let titles: Vec<&str> = read
        .bookmarks
        .iter()
        .map(|kept| kept.item.title.as_str())
        .collect();
    assert_eq!(titles, ["fine"]);
    assert_eq!(read.report.skipped, 2);
}

#[test]
fn bookmarks_past_five_thousand_are_counted_not_read() {
    let mut file = String::new();
    for index in 0..=IMPORT_MAX_BOOKMARKS {
        writeln!(
            file,
            "<DT><A HREF=\"https://example.com/{index}\">{index}</A>"
        )
        .expect("a String takes any text");
    }
    let read =
        bookmarks::read_until(file.as_bytes(), PUBLIC, unhurried()).expect("a bookmarks export");
    assert_eq!(read.bookmarks.len(), IMPORT_MAX_BOOKMARKS);
    assert_eq!(read.report.skipped, 1);
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::LeftOut]
    );
}

#[test]
fn a_tag_of_ever_more_attributes_is_read_no_longer_than_the_reading_time() {
    let mut file = String::from("<DT><A HREF=\"https://example.com/first\">first</A><DT><A ");
    for index in 0..400_000 {
        write!(file, "a{index} ").expect("a String takes any text");
    }
    file.push_str("HREF=\"https://example.com/late\">late</A>");
    let started = Instant::now();
    let read = bookmarks::read(file.as_bytes(), PUBLIC).expect("a bookmarks export");
    let took = started.elapsed();
    assert!(
        took < READING_TIME + Duration::from_secs(10),
        "read for {took:?}"
    );
    assert_eq!(
        read.bookmarks[0].item.title, "first",
        "what was read before is kept"
    );
    assert!(
        codes(&read.report.warnings).contains(&ColdStartWarningCode::Unfinished),
        "the rest is said to be left unread"
    );
}

#[test]
fn pocket_raindrop_and_instapaper_csv_are_read_by_their_headers() {
    let pocket = "title,url,time_added,cursor,tags,status\n\
        Kept,https://example.com/p1,1700000000,abc,go|tools,unread\n\
        Done,http://example.com/p2,1700000001,abd,,archive\n";
    let read = bookmark_rows::read(pocket.as_bytes(), PUBLIC).expect("Pocket's CSV");
    let pocket: Vec<(&str, &[String], bool, Option<i64>)> = read
        .bookmarks
        .iter()
        .map(|kept| {
            (
                kept.item.url.as_str(),
                kept.item.tags.as_slice(),
                kept.is_archived,
                kept.saved_at,
            )
        })
        .collect();
    assert_eq!(
        pocket[0],
        (
            "https://example.com/p1",
            &["go".to_owned(), "tools".to_owned()][..],
            false,
            Some(1_700_000_000_000)
        )
    );
    assert_eq!(pocket[1].0, "https://example.com/p2");
    assert!(pocket[1].2, "Pocket's archive is archived");

    let raindrop = "id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n\
        1,Rust,my note,an excerpt,https://example.com/r1,Dev/Rust,\"a, b\",2024-01-02T03:04:05.000Z,,\"first passage\n\nsecond <passage>\",true\n";
    let read = bookmark_rows::read(raindrop.as_bytes(), PUBLIC).expect("Raindrop's CSV");
    let kept = &read.bookmarks[0];
    assert_eq!(kept.item.tags, ["a", "b", "Rust", "Dev"]);
    assert!(kept.is_starred);
    assert_eq!(kept.saved_at, Some(1_704_164_645_000));
    assert_eq!(kept.item.excerpt, "my note");
    assert_eq!(
        kept.item.content_markdown,
        "my note\n\n> first passage\n\n> second \\<passage\\>"
    );

    let instapaper = "URL,Title,Selection,Folder,Timestamp\n\
        https://example.com/i1,Saved,a passage,Starred,1700000000\n\
        https://example.com/i2,Read,,Archive,1700000001\n\
        https://example.com/i3,Filed,,Essays,1700000002\n";
    let read = bookmark_rows::read(instapaper.as_bytes(), PUBLIC).expect("Instapaper's CSV");
    let marks: Vec<(bool, bool, &[String])> = read
        .bookmarks
        .iter()
        .map(|kept| (kept.is_starred, kept.is_archived, kept.item.tags.as_slice()))
        .collect();
    assert_eq!(
        marks,
        [
            (true, false, &[][..]),
            (false, true, &[][..]),
            (false, false, &["Essays".to_owned()][..])
        ]
    );
}

#[test]
fn a_csv_row_that_is_not_utf8_costs_itself_alone_and_a_file_without_addresses_is_refused() {
    let mut file = b"title,url\nbad \xFF,https://example.com/1\n".to_vec();
    file.extend_from_slice(b"good,https://example.com/2\n");
    let read = bookmark_rows::read(&file, PUBLIC).expect("a CSV of bookmarks");
    assert_eq!(read.bookmarks.len(), 1);
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::Unreadable]
    );
    assert!(bookmark_rows::read(b"title,name\na,b\n", PUBLIC).is_err());
}

#[test]
fn takeout_geojson_reads_lng_lat_in_both_of_its_shapes() {
    let file = br#"{"type":"FeatureCollection","features":[
      {"type":"Feature","geometry":{"type":"Point","coordinates":[126.9780,37.5665]},
       "properties":{"date":"2024-03-01T00:00:00Z","google_maps_url":"http://maps.google.com/?cid=123",
         "location":{"name":"Seoul City Hall","address":"110 Sejong-daero","country_code":"KR"},
         "Comment":"Lunch spot"}},
      {"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},
       "properties":{"Title":"Old Cafe","Google Maps URL":"https://maps.google.com/?cid=456",
         "Location":{"Address":"Tokyo","Country Code":"jp","Geo Coordinates":{"Latitude":"35.6812","Longitude":"139.7671"}}}},
      {"type":"Feature","geometry":{"type":"Point","coordinates":[0,0]},
       "properties":{"google_maps_url":"https://maps.google.com/?cid=789","location":{"name":"Somewhere"}}},
      {"type":"Feature","properties":5},
      {"type":"Feature","properties":{"Title":"nul\u0000here"}}
    ]}"#;
    let read = gmaps::read(file).expect("Takeout's saved places");
    let places = &read.places;
    assert_eq!(places.len(), 3);
    let hall = &places[0];
    assert_eq!(hall.title, "Seoul City Hall");
    let at = hall.location.expect("on the map");
    assert!(
        (at.lat - 37.5665).abs() < 1e-9 && (at.lng - 126.978).abs() < 1e-9,
        "[lng, lat]: {at:?}"
    );
    assert_eq!(hall.maps_url, "https://maps.google.com/?cid=123");
    assert_eq!(hall.one_liner, "Lunch spot");
    assert_eq!(hall.country_code.as_deref(), Some("KR"));
    let old = &places[1];
    assert_eq!(old.title, "Old Cafe");
    assert!(
        old.location
            .is_some_and(|at| (at.lat - 35.6812).abs() < 1e-9),
        "{:?}",
        old.location
    );
    assert_eq!(old.country_code.as_deref(), Some("JP"));
    assert_eq!(places[2].location, None, "(0, 0) is no spot");
    assert_eq!(places[2].maps_url, "https://maps.google.com/?cid=789");
    assert_eq!(
        read.report.skipped, 2,
        "a feature that is no place, and one holding U+0000"
    );
}

#[test]
fn geojson_nested_past_thirty_two_is_refused_before_it_is_parsed() {
    let deep = format!(
        "{{\"features\":{}{}}}",
        "[".repeat(200_000),
        "]".repeat(200_000)
    );
    assert_eq!(
        gmaps::read(deep.as_bytes()).map(|_| ()),
        Err(NotPlaces::TooDeep)
    );
    assert!(
        nests_within(
            br#"{"a":"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[["}"#,
            MOST_NESTING
        ),
        "brackets in a string do not nest"
    );
    assert_eq!(
        gmaps::read(br#"{"type":"Feature"}"#).map(|_| ()),
        Err(NotPlaces::NotCollection)
    );
}

#[test]
fn a_saved_list_csv_reads_each_place_from_its_link_offline() {
    let list = "Title,Note,URL,Tags,Comment\n\
        Cafe Onion,great bread,\"https://www.google.com/maps/place/Cafe+Onion/@37.5445,127.0560,17z/data=!3m1!4b1!4m6!3m5!1s0x0:0x0!8m2!3d37.544581!4d127.055961\",cafe,\n\
        Place id only,,https://www.google.com/maps/place/X/data=!4m2!3m1!1s0x357ca2:0x1a2b,,\n\
        ,,,,\n";
    let read = gmaps::read(list.as_bytes()).expect("a saved list");
    assert_eq!(read.places.len(), 2);
    let onion = read.places[0].location.expect("the pin of the link");
    assert!((onion.lat - 37.544_581).abs() < 1e-9 && (onion.lng - 127.055_961).abs() < 1e-9);
    assert_eq!(read.places[0].notes, "great bread");
    assert_eq!(read.places[0].tags, ["cafe"]);
    assert_eq!(
        read.places[1].location, None,
        "a link of a place's id names no spot"
    );
    assert!(
        read.places[1]
            .maps_url
            .starts_with("https://www.google.com/maps/place/X/")
    );
}

#[test]
fn places_past_five_thousand_are_counted_not_read() {
    let mut list = String::from("Title,URL\n");
    for index in 0..=fvoci_model::catalog::IMPORT_MAX_PLACES {
        writeln!(list, "Place {index},").expect("a String takes any text");
    }
    let read = gmaps::read(list.as_bytes()).expect("a long list");
    assert_eq!(read.places.len(), fvoci_model::catalog::IMPORT_MAX_PLACES);
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::LeftOut]
    );
}

#[test]
fn a_catalog_is_titled_by_its_file() {
    assert_eq!(catalog_title("Saved Places.json"), "Saved Places");
    assert_eq!(catalog_title("가고 싶은 곳.csv"), "가고 싶은 곳");
    assert_eq!(catalog_title("즐겨찾기.CSV"), "즐겨찾기");
    assert_eq!(catalog_title(".json"), "Google Maps");
    assert_eq!(catalog_title("notes.txt"), "notes.txt");
}

#[test]
fn what_an_export_noted_is_kept_as_written_not_as_markup() {
    let text = noted(
        "<script>alert(1)</script> [x](javascript:y)",
        "# not a heading",
    );
    assert!(!text.contains("<script>"), "{text}");
    assert!(text.contains("\\[x\\]\\(javascript:y\\)"), "{text}");
    assert!(text.ends_with("> \\# not a heading"), "{text}");
}

#[test]
fn a_number_of_an_export_is_read_as_seconds_milliseconds_or_microseconds() {
    assert_eq!(saved_at("1700000000"), Some(1_700_000_000_000));
    assert_eq!(saved_at("1700000000123"), Some(1_700_000_000_123));
    assert_eq!(saved_at("1700000000123456"), Some(1_700_000_000_123));
    assert_eq!(saved_at("-5"), None);
    assert_eq!(saved_at("0"), None);
    assert_eq!(saved_at("99999999999999999999"), None);
    assert_eq!(saved_at("soon"), None);
}

#[tokio::test]
async fn a_request_that_goes_away_holds_its_place_until_its_file_is_read() {
    let slots = crate::app::slots::Slots::new(2);
    let slot = slots.take("me").expect("a place");
    let (started, reading) = tokio::sync::oneshot::channel::<()>();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let request = tokio::spawn(super::read_holding(slot, move || {
        started.send(()).expect("the test waits for the read");
        wait.recv().expect("the test lets the read end");
    }));
    reading.await.expect("the read runs");
    request.abort();
    assert!(request.await.is_err_and(|ended| ended.is_cancelled()));
    assert_eq!(
        slots.take("me").err(),
        Some(crate::app::slots::Busy::User),
        "the request went away, and its file is still being read"
    );
    release.send(()).expect("the read waits");
    let freed = tokio::time::timeout(Duration::from_secs(10), async {
        while slots.held() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    freed
        .await
        .expect("the place is given back once the file is read");
}

#[test]
fn csv_folders_past_sixteen_file_a_bookmark_in_its_ancestor_of_that_depth() {
    let folders: Vec<String> = (1..=17).map(|level| format!("f{level}")).collect();
    let rows = format!(
        "url,folder\nhttps://example.com/deep,{}\n",
        folders.join("/")
    );
    let read = bookmark_rows::read(rows.as_bytes(), PUBLIC).expect("a CSV of bookmarks");
    let tags = &read.bookmarks[0].item.tags;
    assert_eq!(
        tags[0], "f16",
        "the innermost folder kept is the 16th: {tags:?}"
    );
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::TooDeep]
    );
}

#[test]
fn html_that_holds_no_bookmark_is_no_bookmarks_export() {
    let feeds = br#"<?xml version="1.0"?><opml version="2.0"><body>
<outline text="Feed" xmlUrl="https://example.com/feed"/></body></opml>"#;
    assert!(
        super::read_bookmarks(feeds, PUBLIC).is_err(),
        "an OPML file chosen as bookmarks"
    );
    let empty = b"<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p></DL><p>";
    assert!(super::read_bookmarks(empty, PUBLIC).is_err());
}

#[test]
fn a_line_break_in_a_note_parts_its_words() {
    let file =
        b"<DL><p><DT><A HREF=\"https://example.com/a\">A</A><DD>first<br>second<p>third</DL>";
    let read = super::read_bookmarks(file, PUBLIC).expect("a bookmarks export");
    assert_eq!(read.bookmarks[0].item.excerpt, "first second third");
}

#[test]
fn a_file_that_ends_in_a_note_keeps_it() {
    let file = b"<DT><A HREF=\"https://example.com/a\">A</A><DD>the last note";
    let read = super::read_bookmarks(file, PUBLIC).expect("a bookmarks export");
    assert_eq!(read.bookmarks[0].item.excerpt, "the last note");
}

#[test]
fn geojson_of_another_type_than_a_feature_collection_is_refused() {
    let feature = br#"{"type":"Feature","features":[]}"#;
    assert_eq!(
        gmaps::read(feature).map(|_| ()),
        Err(NotPlaces::NotCollection)
    );
    let untyped = br#"{"features":[]}"#;
    assert_eq!(
        gmaps::read(untyped).map(|_| ()),
        Err(NotPlaces::NotCollection)
    );
    assert!(gmaps::read(br#"{"type":"FeatureCollection","features":[]}"#).is_ok());
}

#[test]
fn a_place_off_the_map_is_skipped_and_said() {
    let file = br#"{"type":"FeatureCollection","features":[
      {"geometry":{"coordinates":[127,137]},"properties":{"Title":"Upside down"}},
      {"geometry":{"coordinates":[0,0]},"properties":{"Title":"Nowhere known"}}]}"#;
    let read = gmaps::read(file).expect("a collection");
    let titles: Vec<&str> = read
        .places
        .iter()
        .map(|place| place.title.as_str())
        .collect();
    assert_eq!(titles, ["Nowhere known"], "(0, 0) is no spot, and kept");
    assert_eq!(read.report.skipped, 1);
    assert_eq!(
        read.report.warnings,
        [super::ColdStartWarning {
            code: ColdStartWarningCode::RefusedEntry,
            entry: "Upside down".to_owned(),
        }]
    );
}

#[test]
fn csv_rows_past_five_thousand_are_counted_not_read() {
    let mut rows = String::from("url\n");
    for index in 0..=IMPORT_MAX_BOOKMARKS {
        writeln!(rows, "https://example.com/{index}").expect("a String takes any text");
    }
    let read = bookmark_rows::read(rows.as_bytes(), PUBLIC).expect("a CSV of bookmarks");
    assert_eq!(read.bookmarks.len(), IMPORT_MAX_BOOKMARKS);
    assert_eq!(read.report.skipped, 1);
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::LeftOut]
    );
}

#[test]
fn a_folder_line_made_one_title_at_a_time_is_the_titles_joined() {
    let long = "word ".repeat(30);
    let cut = "x".repeat(59);
    let chains: [&[&str]; 5] = [
        &["Tech", "Rust", "Async"],
        &["   ", "Rust"],
        &["", "Tech", "", "Rust"],
        &[long.as_str(), "Tail"],
        &["a\tb", cut.as_str(), "after the cut"],
    ];
    for chain in chains {
        let mut file = String::from("<opml><body>");
        for title in chain {
            write!(file, "<outline text=\"{title}\">").expect("a String takes any text");
        }
        file.push_str("<outline xmlUrl=\"https://example.com/feed\"/>");
        file.push_str(&"</outline>".repeat(chain.len()));
        file.push_str("</body></opml>");
        let read = opml::read_until(file.as_bytes(), unhurried()).expect("an OPML file");
        let named: Vec<&str> = chain
            .iter()
            .copied()
            .filter(|title| !title.is_empty())
            .collect();
        let joined = plain_line(&named.join(" / "), FOLDER_MAX_CHARS);
        assert_eq!(read.feeds[0].folder, joined, "{chain:?}");
    }
}

#[test]
fn a_folder_named_by_bytes_that_are_not_utf8_keeps_none_of_its_bookmarks() {
    let mut file = b"<DL><p><DT><H3>".to_vec();
    file.extend_from_slice("f".repeat(60).as_bytes());
    file.extend_from_slice(
        b"\xE9</H3><DL><p><DT><A HREF=\"https://example.com/in\">in</A></DL><p>",
    );
    file.extend_from_slice(b"<DT><A HREF=\"https://example.com/out\">out</A></DL>");
    let read = super::read_bookmarks(&file, PUBLIC).expect("a bookmarks export");
    let titles: Vec<&str> = read
        .bookmarks
        .iter()
        .map(|kept| kept.item.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["out"],
        "past the 40 characters of its tag, all the same"
    );
    assert_eq!(
        codes(&read.report.warnings),
        [ColdStartWarningCode::Unreadable]
    );
}

#[test]
fn a_tag_is_kept_from_no_more_of_its_text_than_it_takes() {
    let words = "a ".repeat(30);
    let accents = "é".repeat(50);
    let padded = format!("{}rust{}", " ".repeat(100), "\u{1}".repeat(100));
    for raw in [
        "## Read  later",
        "# #b",
        "   ",
        "",
        "x\u{1}y",
        "#",
        &words,
        &accents,
        &padded,
    ] {
        let source = super::tag_source(raw);
        assert_eq!(super::tag_of(source), super::tag_of(raw), "{raw:?}");
        assert!(raw.starts_with(source), "{raw:?}");
    }
    assert_eq!(
        super::tag_source(&words).len(),
        41,
        "up to the 21st word, whose `-` is the 40th character"
    );
    assert_eq!(
        super::tag_source(&accents).len(),
        80,
        "40 characters of two bytes"
    );
    assert_eq!(super::tag_source(&padded), &padded[..104], "up to the word");
}

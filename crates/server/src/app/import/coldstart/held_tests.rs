//! What one file can make the server hold or compute while it is read, counted by the
//! allocator of this test binary on the thread that reads it: files whose few bytes the
//! readers could multiply, each with the bound the reader keeps.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use super::{bookmark_rows, bookmarks, gmaps, opml};
use crate::egress::Addresses;

const PUBLIC: Addresses = Addresses::PublicOnly;

thread_local! {
    static NOW: Cell<usize> = const { Cell::new(0) };
    static MOST: Cell<usize> = const { Cell::new(0) };
    static ALL: Cell<usize> = const { Cell::new(0) };
}

/// The system's allocator, counting what each thread holds, the most it held, and all it
/// was given.
struct Counting;

impl Counting {
    fn took(size: usize) {
        NOW.with(|now| {
            let held = now.get() + size;
            now.set(held);
            MOST.with(|most| most.set(most.get().max(held)));
        });
        ALL.with(|all| all.set(all.get() + size));
    }

    fn gave(size: usize) {
        NOW.with(|now| now.set(now.get().saturating_sub(size)));
    }
}

// SAFETY: every call is handed on to the system's allocator with the arguments it was
// given; the counters are constant-initialized thread locals without a destructor,
// which allocate nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::took(layout.size());
        // SAFETY: the caller keeps the contract of `alloc` for this layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::took(layout.size());
        // SAFETY: the caller keeps the contract of `alloc_zeroed` for this layout.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        Self::gave(layout.size());
        // SAFETY: the caller gives a block this allocator gave it with this layout.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::gave(layout.size());
        Self::took(new_size);
        // SAFETY: the caller gives a block this allocator gave it with this layout, and
        // keeps the contract of `realloc` for the new size.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What this thread held at most while `run` ran, above what it held before, and all it
/// was given meanwhile.
fn cost_of<T>(run: impl FnOnce() -> T) -> (usize, usize, T) {
    let before = NOW.with(Cell::get);
    MOST.with(|most| most.set(before));
    let given = ALL.with(Cell::get);
    let outcome = run();
    let most = MOST.with(Cell::get).saturating_sub(before);
    (most, ALL.with(Cell::get) - given, outcome)
}

/// A deadline no test reaches: for a test of another bound than the reading time.
fn unhurried() -> Instant {
    Instant::now() + Duration::from_secs(3600)
}

#[test]
fn a_bookmark_holds_no_copy_of_the_folders_around_it() {
    // 300 bookmarks in 16 folders of 10,000 characters: the folders copied for each
    // bookmark would be 48 MB of a file of 160 KB.
    let mut file = String::new();
    for level in b'a'..b'q' {
        let name = char::from(level).to_string().repeat(10_000);
        write!(file, "<DT><H3>{name}</H3><DL><p>").expect("a String takes any text");
    }
    for index in 0..300 {
        write!(file, "<DT><A HREF=\"https://e.com/{index}\">x</A>").expect("text");
    }
    let (most, _, read) = cost_of(|| bookmarks::read_until(file.as_bytes(), PUBLIC, unhurried()));
    let read = read.expect("a bookmarks export");
    assert_eq!(read.bookmarks.len(), 300);
    let tags = &read.bookmarks[0].item.tags;
    assert_eq!(tags.len(), 10, "{tags:?}");
    assert!(
        tags[0].starts_with('p') && tags[0].chars().count() == 40,
        "{tags:?}"
    );
    assert!(
        most < 4 * 1024 * 1024,
        "reading {} bytes held {most} at most",
        file.len()
    );
    let budget = bookmarks::Budget {
        ends: unhurried(),
        held_bytes: usize::MAX,
    };
    let (counted, measured) = bookmarks::held_reading(file.as_bytes(), budget);
    assert_eq!(counted, measured, "what the drafts hold is what is counted");
    assert!(counted < 64 * 1024, "the drafts held {counted} bytes");
}

#[test]
fn an_outline_costs_its_own_title_and_not_the_titles_around_it() {
    // 1,000 outlines in 16 outlines of 16 KiB titles: the titles around joined for each
    // outline would be 256 MB made of a file of 270 KB.
    let mut outlines = String::new();
    for level in b'a'..b'q' {
        let title = char::from(level).to_string().repeat(16 * 1024);
        write!(outlines, "<outline text=\"{title}\">").expect("a String takes any text");
    }
    for index in 0..1_000 {
        write!(outlines, "<outline xmlUrl=\"https://e.com/{index}\"/>").expect("text");
    }
    let file = format!("<opml><body>{outlines}</body></opml>");
    let (_, made, read) = cost_of(|| opml::read_until(file.as_bytes(), unhurried()));
    let read = read.expect("an OPML file");
    assert_eq!(read.feeds.len(), 1_000);
    let folder = &read.feeds[0].folder;
    assert_eq!(folder.chars().count(), 60, "{folder}");
    assert!(
        made < 16 * file.len(),
        "reading {} bytes made {made}",
        file.len()
    );
}

#[test]
fn an_opml_file_is_read_no_longer_than_the_reading_time() {
    let mut outlines = String::new();
    for index in 0..100 {
        write!(outlines, "<outline xmlUrl=\"https://e.com/{index}\"/>").expect("text");
    }
    let file = format!("<opml><body>{outlines}</body></opml>");
    let ended = Instant::now();
    let read = opml::read_until(file.as_bytes(), ended).expect("an OPML file");
    assert!(read.feeds.len() < 100, "{} feeds read", read.feeds.len());
    let codes: Vec<_> = read.report.warnings.iter().map(|one| one.code).collect();
    assert_eq!(codes, [super::ColdStartWarningCode::Unfinished]);
}

#[test]
fn a_column_of_tags_holds_ten_however_many_it_names() {
    let commas = ",".repeat(2 * 1024 * 1024);
    let list = format!("Title,URL,Tags\nPlace,,\"a,b,{commas}\"\n");
    let (most, _, read) = cost_of(|| gmaps::read(list.as_bytes()));
    let read = read.expect("a saved list");
    assert_eq!(read.places[0].tags, ["a", "b"]);
    assert!(
        most < 4 * list.len(),
        "reading {} bytes held {most} at most",
        list.len()
    );
}

#[test]
fn a_column_of_folders_or_highlights_holds_what_can_be_kept() {
    let folders = "a/".repeat(1024 * 1024);
    let passages = "a\n\n".repeat(512 * 1024);
    let rows = format!(
        "url,folder,highlights\nhttps://e.com/1,\"{folders}\",\nhttps://e.com/2,,\"{passages}\"\n"
    );
    let (most, _, read) = cost_of(|| bookmark_rows::read(rows.as_bytes(), PUBLIC));
    let read = read.expect("a CSV of bookmarks");
    assert_eq!(read.bookmarks.len(), 2);
    assert!(
        most < 4 * rows.len(),
        "reading {} bytes held {most} at most",
        rows.len()
    );
}

/// What reading the `GeoJSON` file `file` held at most, the file read as a collection.
fn geojson_held(file: &str) -> (usize, gmaps::Places) {
    let (most, _, read) = cost_of(|| gmaps::read(file.as_bytes()));
    (most, read.expect("a collection"))
}

/// Two million numbers, apart by commas, and one more.
fn numbers() -> String {
    format!("{}1", "1,".repeat(2 * 1024 * 1024))
}

#[test]
fn geojson_holds_the_features_a_catalog_takes_and_counts_the_rest() {
    let file = format!(
        r#"{{"type":"FeatureCollection","features":[{}]}}"#,
        numbers()
    );
    let (most, read) = geojson_held(&file);
    assert!(
        most < 4 * file.len(),
        "reading {} bytes held {most}",
        file.len()
    );
    // Each of the 5,000 read is no place; the rest are counted, never read.
    assert_eq!(
        read.report.skipped,
        2 * 1024 * 1024 + 1,
        "every feature is counted"
    );
    let codes: Vec<_> = read.report.warnings.iter().map(|one| one.code).collect();
    assert!(
        codes.contains(&super::ColdStartWarningCode::LeftOut),
        "{codes:?}"
    );
}

#[test]
fn a_position_holds_the_two_numbers_it_is() {
    let file = format!(
        r#"{{"type":"FeatureCollection","features":[{{"geometry":{{"coordinates":[{}]}}}}]}}"#,
        numbers()
    );
    let (most, _) = geojson_held(&file);
    assert!(
        most < 4 * file.len(),
        "reading {} bytes held {most}",
        file.len()
    );
}

#[test]
fn degrees_that_are_neither_a_number_nor_a_text_are_refused_as_they_are_met() {
    let file = format!(
        r#"{{"type":"FeatureCollection","features":[{{"properties":{{"Title":"x",
          "Location":{{"Geo Coordinates":{{"Latitude":[{}]}}}}}}}}]}}"#,
        numbers()
    );
    let (most, _) = geojson_held(&file);
    assert!(
        most < 4 * file.len(),
        "reading {} bytes held {most}",
        file.len()
    );
}

#[test]
fn bookmarks_past_what_their_drafts_may_hold_are_counted_not_read() {
    let mut file = String::new();
    for index in 0..100 {
        let title = "t".repeat(1_000);
        write!(file, "<DT><A HREF=\"https://e.com/{index}\">{title}</A>").expect("text");
    }
    let budget = bookmarks::Budget {
        ends: unhurried(),
        held_bytes: 10_000,
    };
    let read = bookmarks::read_within(file.as_bytes(), PUBLIC, budget).expect("a bookmarks export");
    let kept = read.bookmarks.len();
    assert!((10..=11).contains(&kept), "{kept} kept of 100");
    assert_eq!(usize::try_from(read.report.skipped).ok(), Some(100 - kept));
    let codes: Vec<_> = read.report.warnings.iter().map(|one| one.code).collect();
    assert_eq!(codes, [super::ColdStartWarningCode::LeftOut]);
}

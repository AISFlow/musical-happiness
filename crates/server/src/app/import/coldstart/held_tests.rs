//! What one file can make the server hold or compute while it is read, counted by the
//! allocator of the unit tests ([`super::super::heap`]) on the thread that reads it:
//! files whose few bytes the readers could multiply, each with the bound the reader
//! keeps.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use super::super::heap::{made_by, peak_of};
use super::{bookmark_rows, bookmarks, gmaps, opml};
use crate::egress::Addresses;

const PUBLIC: Addresses = Addresses::PublicOnly;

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
    let (read, most) = peak_of(|| bookmarks::read_until(file.as_bytes(), PUBLIC, unhurried()));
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
    let (read, made) = made_by(|| opml::read_until(file.as_bytes(), unhurried()));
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
    let (read, most) = peak_of(|| gmaps::read(list.as_bytes()));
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
    let (read, most) = peak_of(|| bookmark_rows::read(rows.as_bytes(), PUBLIC));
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
    let (read, most) = peak_of(|| gmaps::read(file.as_bytes()));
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

/// What the drafts of a bookmarks export may hold is taken before a bookmark is kept:
/// one whose title or note would pass it is left out, with those after it.
#[test]
fn bookmarks_past_what_their_drafts_may_hold_are_counted_not_read() {
    let mut file = String::new();
    for index in 0..100 {
        let title = "t".repeat(1_000);
        write!(file, "<DT><A HREF=\"https://e.com/{index:03}\">{title}</A>").expect("text");
    }
    // Each holds its address (17 bytes) and its title (1,000): nine hold 9,153.
    for (held_bytes, kept) in [(9_153, 9), (9_152, 8)] {
        let budget = bookmarks::Budget {
            ends: unhurried(),
            held_bytes,
        };
        let read =
            bookmarks::read_within(file.as_bytes(), PUBLIC, budget).expect("a bookmarks export");
        assert_eq!(read.bookmarks.len(), kept, "kept within {held_bytes} bytes");
        assert_eq!(usize::try_from(read.report.skipped).ok(), Some(100 - kept));
        let codes: Vec<_> = read.report.warnings.iter().map(|one| one.code).collect();
        assert_eq!(codes, [super::ColdStartWarningCode::LeftOut]);
        let (_, measured) = bookmarks::held_reading(file.as_bytes(), budget);
        assert!(
            measured <= held_bytes,
            "{measured} held within {held_bytes}"
        );
    }
    // Each holds 118 bytes with its note: the third's address and title fit in 254, and
    // its note does not, so it is left out, its note given to none.
    let note = "n".repeat(100);
    let mut file = String::new();
    for index in 0..3 {
        write!(
            file,
            "<DT><A HREF=\"https://e.com/{index:03}\">t</A><DD>{note}"
        )
        .expect("text");
    }
    let budget = bookmarks::Budget {
        ends: unhurried(),
        held_bytes: 2 * 118 + 18,
    };
    let read = bookmarks::read_within(file.as_bytes(), PUBLIC, budget).expect("a bookmarks export");
    let notes: Vec<_> = read
        .bookmarks
        .iter()
        .map(|one| one.item.excerpt.as_str())
        .collect();
    assert_eq!(
        notes,
        [note.as_str(), note.as_str()],
        "two kept, each its note"
    );
    assert_eq!(read.report.skipped, 1);
}

/// What the drafts of a CSV of bookmarks may hold is taken before a row is kept: at the
/// most, the row that fills it is kept; a byte short, it is left out with the rows after.
#[test]
fn rows_of_bookmarks_past_what_their_drafts_may_hold_are_left_out() {
    let title = "x".repeat(100);
    let mut file = String::from("url,title\n");
    for index in 0..5 {
        writeln!(file, "https://e.com/{index:03},{title}").expect("a row");
    }
    // Each row holds its address (17 bytes) and its title (100).
    for (most, kept) in [(3 * 117, 3), (3 * 117 - 1, 2)] {
        let read =
            bookmark_rows::read_holding(file.as_bytes(), PUBLIC, most).expect("a CSV of bookmarks");
        assert_eq!(read.bookmarks.len(), kept, "kept within {most} bytes");
        assert_eq!(usize::try_from(read.report.skipped).ok(), Some(5 - kept));
        let codes: Vec<_> = read.report.warnings.iter().map(|one| one.code).collect();
        assert_eq!(codes, [super::ColdStartWarningCode::LeftOut]);
    }
}

/// What reading the CSV `file` of bookmarks held at most, asserted under four times its
/// size, and what was read.
fn bookmark_rows_held(file: &str) -> bookmarks::Bookmarks {
    let (read, most) = peak_of(|| bookmark_rows::read(file.as_bytes(), PUBLIC));
    assert!(
        most < 4 * file.len(),
        "reading {} bytes of bookmarks held {most} at most",
        file.len()
    );
    read.expect("a CSV of bookmarks")
}

/// What reading the saved list `file` held at most, asserted under four times its size,
/// and what was read.
fn place_rows_held(file: &str) -> gmaps::Places {
    let (read, most) = peak_of(|| gmaps::read(file.as_bytes()));
    assert!(
        most < 4 * file.len(),
        "reading {} bytes of places held {most} at most",
        file.len()
    );
    read.expect("a saved list")
}

#[test]
fn a_first_row_of_millions_of_columns_holds_none_past_those_an_export_has() {
    let commas = ",".repeat(2 * 1024 * 1024);
    let read = bookmark_rows_held(&format!("url{commas}\nhttps://e.com/1\n"));
    assert_eq!(read.bookmarks.len(), 1);
    let read = place_rows_held(&format!("Title{commas}\nPlace\n"));
    assert_eq!(read.places.len(), 1);
}

#[test]
fn a_row_of_millions_of_fields_holds_only_the_columns_read() {
    let commas = ",".repeat(2 * 1024 * 1024);
    let read = bookmark_rows_held(&format!("url,title\nhttps://e.com/1,a{commas}\n"));
    assert_eq!(read.bookmarks[0].item.title, "a");
    let read = place_rows_held(&format!("Title,Note\nPlace,a{commas}\n"));
    assert_eq!(read.places[0].notes, "a");
}

#[test]
fn a_link_longer_than_an_entry_keeps_is_not_read_for_a_spot() {
    let commas = ",".repeat(2 * 1024 * 1024);
    let read = place_rows_held(&format!(
        "Title,URL\nPlace,\"https://maps.google.com/?q=37.5,127.0{commas}\"\n"
    ));
    let place = &read.places[0];
    assert_eq!((place.location, place.maps_url.as_str()), (None, ""));
}

#[test]
fn a_tag_holds_the_forty_characters_it_keeps_however_long_its_text() {
    let words = "a ".repeat(1024 * 1024);
    let read = place_rows_held(&format!("Title,Tags\nPlace,\"{words}\"\n"));
    let tag = "a-".repeat(20);
    assert_eq!(read.places[0].tags, [tag.as_str()]);
    let file = format!("<DT><A HREF=\"https://e.com/\" TAGS=\"{words}\">x</A>");
    let (read, most) = peak_of(|| bookmarks::read_until(file.as_bytes(), PUBLIC, unhurried()));
    assert!(
        most < 4 * file.len(),
        "reading {} bytes held {most} at most",
        file.len()
    );
    assert_eq!(
        read.expect("a bookmarks export").bookmarks[0].item.tags,
        [tag]
    );
}

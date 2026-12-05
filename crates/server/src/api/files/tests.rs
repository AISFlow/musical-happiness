use super::*;

#[test]
fn parse_range_single_range() {
    assert_eq!(
        parse_range("bytes=0-7", 33),
        RangeResult::Satisfiable { start: 0, end: 7 },
        "a leading range"
    );
}

#[test]
fn parse_range_past_the_end_is_not_satisfiable() {
    assert_eq!(
        parse_range("bytes=1000-2000", 33),
        RangeResult::NotSatisfiable,
        "a range past the end"
    );
}

#[test]
fn parse_range_suffix_and_open_ends() {
    assert_eq!(
        parse_range("bytes=-5", 33),
        RangeResult::Satisfiable { start: 28, end: 32 },
        "the last five bytes"
    );
    assert_eq!(
        parse_range("bytes=10-", 33),
        RangeResult::Satisfiable { start: 10, end: 32 },
        "from an offset to the end"
    );
}

#[test]
fn parse_range_clamps_the_end() {
    assert_eq!(
        parse_range("bytes=0-99999", 33),
        RangeResult::Satisfiable { start: 0, end: 32 },
        "an end past the file is clamped"
    );
}

#[test]
fn parse_range_rejects_a_bad_unit_and_serves_multiple_whole() {
    assert_eq!(
        parse_range("lines=0-1", 33),
        RangeResult::Invalid,
        "a bad unit"
    );
    assert_eq!(
        parse_range("bytes=0-1,4-5", 33),
        RangeResult::Full,
        "more than one range serves the whole file"
    );
}

/// A download is saved under the name its file was uploaded with, composed; a record
/// whose name is none of a file (blank, `.`, a directory) is saved under its stored name.
#[test]
fn a_download_is_saved_under_the_name_it_was_uploaded_with() {
    let record = |name: &str| FileRecord {
        stored_name: "7a.hwp".to_owned(),
        name: name.to_owned(),
        ..FileRecord::default()
    };
    let saved = |name: &str| saved_as(&record(name)).expect("a name").into_string();
    let decomposed = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}.hwp";
    assert_eq!(saved(decomposed), "회의록.hwp", "composed");
    assert_eq!(saved("../../etc/passwd"), "passwd", "its last segment");
    assert_eq!(saved(r"..\..\boot.ini"), "boot.ini");
    for none in ["", "  ", ".", "..", "dir/", r"dir\", "a/..", "a\u{202E}b"] {
        assert_eq!(saved(none), "7a.hwp", "{none:?}");
    }
    let nameless = FileRecord::default();
    assert!(
        saved_as(&nameless).is_err(),
        "no name at all is the server's failure"
    );
}

#[test]
fn content_type_rules() {
    assert_eq!(
        content_type_for(""),
        "application/octet-stream",
        "unknown is octet-stream"
    );
    assert_eq!(
        content_type_for("text/html; charset=utf-8"),
        "text/plain",
        "an unsafe type is plain text"
    );
    assert_eq!(
        content_type_for("image/png"),
        "image/png",
        "a safe type is kept"
    );
}

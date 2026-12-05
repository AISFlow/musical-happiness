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

/// What a test writes the log to.
#[derive(Clone, Default)]
struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("the log").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A record is written with a name of a file, so one saved under its stored name is a
/// fault of the server: it is told where a server's faults are watched for, as a
/// warning that names the file.
#[test]
fn a_download_saved_under_its_stored_name_is_warned_of() {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || writer.clone())
        .finish();
    let record = FileRecord {
        id: "0197a5a0-0000-7000-8000-00000000000f".to_owned(),
        stored_name: "7a.hwp".to_owned(),
        name: "a\u{202E}b".to_owned(),
        ..FileRecord::default()
    };
    let saved = tracing::subscriber::with_default(subscriber, || saved_as(&record));
    assert_eq!(saved.expect("a name").into_string(), "7a.hwp");
    let log = String::from_utf8(captured.0.lock().expect("the log").clone()).expect("text");
    assert!(
        log.contains("WARN") && log.contains(&record.id) && log.contains("stored name"),
        "{log}"
    );
}

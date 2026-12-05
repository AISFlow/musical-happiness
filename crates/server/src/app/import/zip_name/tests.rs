use std::io::{Cursor, Write as _};

use encoding_rs::EUC_KR;
use fvoci_model::new_id;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use zip::write::SimpleFileOptions;

use super::*;
use crate::app::import::bundle::{SafeBundle, resolve_relative_bundle_path};
use crate::app::import::summary::BundleLimits;
use crate::error::Reason;

/// The path of the entry of name `raw` and `flags`.
fn path_of(raw: &[u8], flags: u16) -> Result<String, UnreadableName> {
    entry_name(raw, flags).map(|name| name.path)
}

/// The CP949 bytes of `name`, as a Korean Windows writes them.
fn cp949(name: &str) -> Vec<u8> {
    let (bytes, _, unmappable) = EUC_KR.encode(name);
    assert!(!unmappable, "{name} is in CP949");
    bytes.into_owned()
}

#[test]
fn a_name_is_utf8_where_it_says_so_or_is_so_and_else_cp949() {
    let composed = "자료/회의록.txt";
    let decomposed: String = composed.nfd().collect();
    assert_eq!(
        path_of(decomposed.as_bytes(), UTF8_NAME),
        Ok(composed.to_owned())
    );
    assert_eq!(
        path_of(decomposed.as_bytes(), 0),
        Ok(composed.to_owned()),
        "no bit"
    );
    let windows = cp949(composed);
    assert!(
        std::str::from_utf8(&windows).is_err(),
        "the fixture is not UTF-8"
    );
    assert_eq!(path_of(&windows, 0), Ok(composed.to_owned()));
    assert_eq!(
        path_of(&windows, UTF8_NAME),
        Err(UnreadableName::MarkedUtf8),
        "the bit is believed"
    );
    // A byte no lead of CP949 takes, and a lead without its trail: never U+FFFD.
    assert_eq!(path_of(b"a\xFFb", 0), Err(UnreadableName::Unknown));
    assert_eq!(path_of(b"a\xB0", 0), Err(UnreadableName::Unknown));
    assert_eq!(path_of(b"notes.md", 0), Ok("notes.md".to_owned()));
}

#[test]
fn what_macos_adds_beside_the_files_is_metadata() {
    for parts in [
        &["__MACOSX", "자료", "._회의록.txt"][..],
        &["자료", "._회의록.txt"],
        &["._x"],
        &["자료", ".DS_Store"],
    ] {
        assert!(is_macos_metadata(parts), "{parts:?}");
    }
    for parts in [
        &["자료", "회의록.txt"][..],
        &[".hidden"],
        &["_.txt"],
        &["a._b"],
    ] {
        assert!(!is_macos_metadata(parts), "{parts:?}");
    }
}

/// An archive the way Windows Explorer makes one on a Korean Windows: the names in CP949,
/// bit 11 clear. Written with ASCII names of the same length, which the writer does not
/// mark, and the names put in place in the local and the central headers after.
fn explorer_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut names = Vec::new();
    for (index, (name, bytes)) in entries.iter().enumerate() {
        let windows = cp949(name);
        let mut placeholder = format!("{index:02}");
        placeholder.push_str(&"x".repeat(windows.len() - placeholder.len()));
        writer
            .start_file(placeholder.as_str(), options)
            .expect("an entry");
        writer.write_all(bytes).expect("its bytes");
        names.push((placeholder.into_bytes(), windows));
    }
    let mut raw = writer.finish().expect("an archive").into_inner();
    for (placeholder, windows) in names {
        let mut replaced = 0;
        while let Some(at) = raw
            .windows(placeholder.len())
            .position(|w| w == placeholder)
        {
            raw[at..at + windows.len()].copy_from_slice(&windows);
            replaced += 1;
        }
        assert_eq!(replaced, 2, "in the local and the central header");
    }
    raw
}

#[tokio::test]
async fn an_archive_of_a_korean_windows_reads_as_its_names() {
    let dir = std::env::temp_dir().join(format!("fvoci-zip-name-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("explorer.zip");
    let raw = explorer_zip(&[
        ("자료/회의록.md", b"# minutes"),
        ("자료/._회의록.md", b"\0\x05\x16\x07"),
        ("__MACOSX/자료/._회의록.md", b"\0\x05\x16\x07"),
    ]);
    std::fs::write(&path, &raw).expect("the archive");
    {
        let mut archive = zip::ZipArchive::new(Cursor::new(&raw)).expect("a ZIP");
        let entry = archive.by_index_raw(0).expect("the first entry");
        assert_eq!(entry.flags().as_u16() & UTF8_NAME, 0, "no bit 11");
        assert_eq!(entry.name_raw(), cp949("자료/회의록.md").as_slice());
        assert!(std::str::from_utf8(entry.name_raw()).is_err(), "not UTF-8");
    }
    let bundle = SafeBundle::open(&path, &dir, BundleLimits::default())
        .await
        .expect("the archive opens");
    let paths: Vec<&str> = bundle
        .entries()
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(
        paths,
        ["자료/회의록.md"],
        "the AppleDouble files are left out"
    );
    let text = bundle
        .read_text(&bundle.entries()[0], 1024)
        .await
        .expect("its text");
    assert_eq!(text, "# minutes");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What macOS zips is decomposed, its links too: the link finds its entry, both composed.
#[tokio::test]
async fn a_link_written_decomposed_finds_its_entry() {
    let dir = std::env::temp_dir().join(format!("fvoci-zip-nfd-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("macos.zip");
    let folder: String = "자료".nfd().collect();
    let page = format!("{folder}/{}", "회의록.md".nfd().collect::<String>());
    let picture: String = "사진.png".nfd().collect();
    let image = format!("{folder}/{picture}");
    let link = utf8_percent_encode(&picture, NON_ALPHANUMERIC).to_string();
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file(page.as_str(), options).expect("the page");
    writer
        .write_all(format!("![a picture]({link})").as_bytes())
        .expect("its text");
    writer
        .start_file(image.as_str(), options)
        .expect("the picture");
    writer.write_all(b"\x89PNG").expect("its bytes");
    std::fs::write(&path, writer.finish().expect("an archive").into_inner()).expect("the archive");
    let bundle = SafeBundle::open(&path, &dir, BundleLimits::default())
        .await
        .expect("the archive opens");
    let mut paths: Vec<&str> = bundle
        .entries()
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    paths.sort_unstable();
    assert_eq!(paths, ["자료/사진.png", "자료/회의록.md"], "composed");
    let resolved = resolve_relative_bundle_path("자료", &link);
    assert_eq!(resolved.as_deref(), Some("자료/사진.png"), "{link}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An archive made on Linux can hold `café.md` written composed and decomposed side by
/// side, which are one path once composed: the bundle is refused, naming both, whether the
/// two are pages or the files beside them, and wherever the second comes.
#[tokio::test]
async fn two_entries_of_one_composed_path_refuse_the_bundle() {
    let page = "자료/caf\u{e9}.md";
    let picture = "자료/사진.png";
    for (kind, composed, before) in [("pages", page, true), ("files", picture, false)] {
        let decomposed: String = composed.nfd().collect();
        assert_ne!(decomposed, composed, "{kind}: two names");
        let dir = std::env::temp_dir().join(format!("fvoci-zip-collide-{}", new_id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("linux.zip");
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let mut names = vec![composed, decomposed.as_str(), "자료/index.md"];
        if !before {
            names.reverse();
        }
        for name in names {
            writer.start_file(name, options).expect("an entry");
            writer.write_all(b"# x").expect("its bytes");
        }
        std::fs::write(&path, writer.finish().expect("an archive").into_inner())
            .expect("the archive");
        let refused = SafeBundle::open(&path, &dir, BundleLimits::default())
            .await
            .map(|_| ())
            .expect_err("two entries of one path");
        assert_eq!(
            refused.reason(),
            Some(Reason::ArchiveEntriesCollide),
            "{kind}: {refused}"
        );
        let detail = refused.to_string();
        for written in [composed, decomposed.as_str()] {
            assert!(detail.contains(&spelled(written)), "{kind}: {detail}");
        }
        assert_ne!(
            spelled(composed),
            spelled(&decomposed),
            "{kind}: told apart"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The entry written `written` in the archive `archive`, at the root of it.
fn entry(written: &str, archive: usize) -> EntryPath {
    let name = EntryName {
        path: written.nfc().collect(),
        written: written.to_owned(),
    };
    EntryPath::default()
        .nested(archive)
        .join(name.path.clone(), &name)
}

/// The parts of an export split in several may each hold an entry of one name: it is read
/// once. One archive holds a name once; two that are one once read, in CP949 and UTF-8 or
/// composed and decomposed, refuse it, as do two such names of two archives.
#[test]
fn an_entry_of_another_part_is_read_once_and_another_of_its_path_refuses() {
    let composed = "x/caf\u{e9}.md";
    let decomposed: String = composed.nfd().collect();
    let mut paths = EntryPaths::default();
    assert_eq!(paths.claim(&entry(composed, 0)).ok(), Some(true));
    assert_eq!(paths.claim(&entry(composed, 1)).ok(), Some(false));
    for (written, archive) in [
        (composed, 0),
        (decomposed.as_str(), 0),
        (decomposed.as_str(), 2),
    ] {
        let refused = paths
            .claim(&entry(written, archive))
            .expect_err("another entry of the path");
        assert_eq!(
            refused.reason(),
            Some(Reason::ArchiveEntriesCollide),
            "{written:?} of {archive}"
        );
    }
}

/// The bytes of an archive of `entries`, each a name and its bytes, stored.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("an entry");
        writer.write_all(bytes).expect("its bytes");
    }
    writer.finish().expect("an archive").into_inner()
}

/// The paths of the entries of the bundle `outer`, sorted, or why it is refused.
async fn bundle_paths(outer: Vec<u8>) -> Result<Vec<String>, AppError> {
    let dir = std::env::temp_dir().join(format!("fvoci-zip-nested-{}", new_id()));
    std::fs::create_dir_all(&dir).expect("a directory");
    let path = dir.join("outer.zip");
    std::fs::write(&path, outer).expect("the archive");
    let opened = SafeBundle::open(&path, &dir, BundleLimits::default())
        .await
        .map(|bundle| {
            let mut paths: Vec<String> = bundle.entries().iter().map(|e| e.path.clone()).collect();
            paths.sort_unstable();
            paths
        });
    let _ = std::fs::remove_dir_all(&dir);
    opened
}

/// Two archives nested in folders of names that are one once composed, `café/` written
/// composed and decomposed, each with a `page.md` of its own: the two pages are one path,
/// and refuse the bundle, each named by the folder it was written in.
#[tokio::test]
async fn pages_of_archives_nested_in_folders_of_one_composed_name_refuse_the_bundle() {
    let composed = "caf\u{e9}";
    let decomposed: String = composed.nfd().collect();
    let (one, two) = (
        zip_of(&[("page.md", &b"# one"[..])]),
        zip_of(&[("page.md", &b"# two"[..])]),
    );
    let (first, second) = (
        format!("{composed}/part.zip"),
        format!("{decomposed}/part.zip"),
    );
    let outer = zip_of(&[
        (first.as_str(), one.as_slice()),
        (second.as_str(), two.as_slice()),
    ]);
    let refused = bundle_paths(outer)
        .await
        .expect_err("two pages of one path");
    assert_eq!(
        refused.reason(),
        Some(Reason::ArchiveEntriesCollide),
        "{refused}"
    );
    let detail = refused.to_string();
    for folder in [composed, decomposed.as_str()] {
        assert!(
            detail.contains(&spelled(&format!("{folder}/page.md"))),
            "{detail}"
        );
    }
}

/// The parts of an export split in several, nested in the one downloaded, may each hold an
/// entry of one name, written alike: it is read once, beside what each holds of its own.
#[tokio::test]
async fn an_entry_every_part_of_a_split_export_holds_is_read_once() {
    let part = |own: &str| zip_of(&[("Export/index.md", &b"# index"[..]), (own, &b"# own"[..])]);
    let (one, two) = (part("Export/a.md"), part("Export/b.md"));
    let outer = zip_of(&[
        ("Export-Part-1.zip", one.as_slice()),
        ("Export-Part-2.zip", two.as_slice()),
    ]);
    assert_eq!(
        bundle_paths(outer).await.expect("the export opens"),
        ["Export/a.md", "Export/b.md", "Export/index.md"]
    );
}

#[test]
fn a_name_is_kept_as_it_was_written_beside_its_path() {
    let decomposed: String = "caf\u{e9}.md".nfd().collect();
    let name = entry_name(decomposed.as_bytes(), 0).expect("a name");
    assert_eq!(
        (name.path.as_str(), name.written.as_str()),
        ("caf\u{e9}.md", decomposed.as_str())
    );
    assert_eq!(spelled(&decomposed), "cafe\\u{301}.md");
}

//! Unit tests for external import security defenses, Markdown conversion, and Notion CSV inference.

mod markdown;
mod notion;
mod trello;

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};

use fvoci_model::new_id;
use zip::write::SimpleFileOptions;

use super::bundle::{SafeBundle, check_json_safety, resolve_relative_bundle_path};
use super::bundle_path::{PathCheck, validate_bundle_path};
use super::summary::{BundleLimits, ImportFormat};
use crate::error::ErrorKind;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-import-unit-{}", new_id()));
        std::fs::create_dir_all(&path).expect("create unit test temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_zip_entries(path: &Path, entries: &[(&str, &[u8], SimpleFileOptions)]) {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, opts) in entries {
        writer.start_file(*name, *opts).expect("start zip entry");
        writer.write_all(bytes).expect("write zip entry");
    }
    let data = writer.finish().expect("finish zip").into_inner();
    std::fs::write(path, data).expect("write zip to disk");
}

#[test]
fn import_format_round_trips_strings() {
    for (wire, expected) in [
        ("fvoci", ImportFormat::Fvoci),
        ("trello", ImportFormat::Trello),
        ("notion", ImportFormat::Notion),
    ] {
        let parsed: ImportFormat = wire.parse().expect("known format parses");
        assert_eq!(parsed, expected, "parsed format matches {wire}");
        assert_eq!(parsed.as_str(), wire, "as_str matches {wire}");
        assert_eq!(parsed.to_string(), wire, "Display matches {wire}");
    }
    assert!(
        "clickup".parse::<ImportFormat>().is_err(),
        "unknown format is rejected"
    );
}

#[test]
fn bundle_path_validation_rejects_traversal_and_special_paths() {
    let limits = BundleLimits {
        max_path_depth: 4,
        max_path_bytes: 64,
        max_entry_name_chars: 16,
        ..BundleLimits::default()
    };

    let rejected = [
        "",
        "../etc/passwd",
        "a/../../b",
        "/abs/path.md",
        "\\windows\\path.md",
        "dir\\file.md",
        "C:evil.md",
        "C:/evil.md",
        "dir/D:evil.md",
        "bad\0name.md",
        "bad\nname.md",
        "dir//file.md",
        "a/b/c/d/e.md",
        "this-segment-is-way-too-long.md",
        "aaaaaaaaaaaa/bbbbbbbbbbbb/cccccccccccc/dddddddddddd/eeeeeeeeeeee",
    ];
    for raw in rejected {
        assert!(
            validate_bundle_path(raw, &limits).is_err(),
            "path {raw:?} rejected"
        );
    }

    assert_eq!(
        validate_bundle_path("docs/sub/page.md", &limits).expect("valid nested path"),
        PathCheck::File("docs/sub/page.md".to_owned()),
        "normal relative path accepted"
    );
    assert_eq!(
        validate_bundle_path("./docs/./page.md", &limits).expect("dot segments stripped"),
        PathCheck::File("docs/page.md".to_owned()),
        "dot segments normalized"
    );
    assert_eq!(
        validate_bundle_path("docs/", &limits).expect("directory accepted"),
        PathCheck::Directory,
        "directory entry classified"
    );
    assert_eq!(
        validate_bundle_path("__MACOSX/._page.md", &limits).expect("macos metadata"),
        PathCheck::MetadataIgnored,
        "__MACOSX ignored"
    );
    assert_eq!(
        validate_bundle_path("docs/.DS_Store", &limits).expect("ds_store metadata"),
        PathCheck::MetadataIgnored,
        ".DS_Store ignored"
    );
}

#[test]
fn relative_bundle_path_blocks_escapes_and_schemes() {
    assert_eq!(
        resolve_relative_bundle_path("", "../outside.png"),
        None,
        "parent escape from bundle root must not resolve"
    );
    for bad in [
        "",
        "../../outside.png",
        "a/../../../outside.png",
        "/etc/passwd",
        "https://example.com/pic.png",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "C:/secret.txt",
        "sub%2F..%2F..%2F..%2Fsecret.txt",
        "evil%00.png",
        "broken%ZZ.png",
        "a\\b.png",
    ] {
        assert_eq!(
            resolve_relative_bundle_path("docs", bad),
            None,
            "target {bad:?} must not resolve"
        );
    }
    assert_eq!(
        resolve_relative_bundle_path("docs/sub", "../img/pic%201.png#top?v=2"),
        Some("docs/img/pic 1.png".to_owned()),
        "valid relative path with percent-encoding and fragment resolves"
    );
}

#[test]
fn json_safety_rejects_nul_escaped_nul_and_deep_nesting() {
    let nul_err = check_json_safety(b"{\"a\":\"\0\"}", 64).expect_err("NUL rejected");
    assert_eq!(nul_err.kind(), ErrorKind::BadRequest, "NUL is 400");

    let esc_nul = check_json_safety(br#"{"a":"hello\u0000world"}"#, 64)
        .expect_err("JSON \\u0000 escape rejected");
    assert_eq!(
        esc_nul.kind(),
        ErrorKind::BadRequest,
        "escaped \\u0000 is 400"
    );

    let literal_backslash = check_json_safety(br#"{"a":"literal \\u0000 text"}"#, 64);
    assert!(
        literal_backslash.is_ok(),
        "escaped backslash followed by u0000 is ordinary text"
    );

    let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
    let depth_err = check_json_safety(deep.as_bytes(), 64).expect_err("depth 65 rejected");
    assert_eq!(depth_err.kind(), ErrorKind::BadRequest, "deep JSON is 400");

    let inside_string = format!("{{\"text\":\"{}\"}}", "{[[[[[[[[[[".repeat(20));
    assert!(
        check_json_safety(inside_string.as_bytes(), 8).is_ok(),
        "braces inside quoted JSON strings do not count toward nesting"
    );
}

/// Builds a single-entry ZIP whose central-directory Unix mode is patched to `unix_mode`.
fn zip_with_unix_mode(name: &str, bytes: &[u8], unix_mode: u32) -> Vec<u8> {
    let opts = SimpleFileOptions::default().unix_permissions(0o644);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file(name, opts).expect("start entry");
    writer.write_all(bytes).expect("write entry");
    let mut raw = writer.finish().expect("finish zip").into_inner();
    // Locate the central directory file header (`PK\x01\x02`); external attributes sit at +38..+42.
    let pos = raw
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("central directory header present");
    let ext_attrs = (unix_mode << 16).to_le_bytes();
    raw[pos + 38..pos + 42].copy_from_slice(&ext_attrs);
    raw
}

#[tokio::test]
async fn safe_bundle_rejects_symlinks_and_special_unix_modes() {
    let dir = TestDir::new();
    let limits = BundleLimits::default();

    // Real ZIP symlink created with `ZipWriter::add_symlink`.
    let symlink_path = dir.path().join("symlink.zip");
    {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink("note.md", "/etc/passwd", SimpleFileOptions::default())
            .expect("add symlink");
        std::fs::write(&symlink_path, writer.finish().expect("finish").into_inner())
            .expect("write symlink zip");
    }
    let err = SafeBundle::open(&symlink_path, dir.path(), limits)
        .await
        .expect_err("symlink entry must fail");
    assert_eq!(err.kind(), ErrorKind::BadRequest, "symlink rejected as 400");

    for (label, mode) in [("fifo", 0o010_644), ("char_device", 0o020_600)] {
        let zip_path = dir.path().join(format!("{label}.zip"));
        std::fs::write(&zip_path, zip_with_unix_mode("note.md", b"hello", mode))
            .expect("write patched zip");
        let err = SafeBundle::open(&zip_path, dir.path(), limits)
            .await
            .expect_err("special mode must fail");
        assert_eq!(
            err.kind(),
            ErrorKind::BadRequest,
            "{label} rejected with 400"
        );
    }
}

#[tokio::test]
async fn safe_bundle_rejects_zip_bombs_and_size_overflow() {
    let dir = TestDir::new();
    let deflated =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    // 1. High compression ratio bomb: 2 MiB of zeros compresses to ~2 KiB (> 100:1).
    let bomb_path = dir.path().join("bomb.zip");
    let zeros = vec![0_u8; 2 * 1024 * 1024];
    write_zip_entries(&bomb_path, &[("bomb.md", &zeros, deflated)]);
    let err = SafeBundle::open(&bomb_path, dir.path(), BundleLimits::default())
        .await
        .expect_err("zip bomb must be rejected");
    assert_eq!(
        err.kind(),
        ErrorKind::PayloadTooLarge,
        "compression ratio violation is 413"
    );

    // 2. Total unpacked bytes ceiling across multiple stored entries.
    let total_path = dir.path().join("total.zip");
    let chunk = vec![b'a'; 600];
    write_zip_entries(
        &total_path,
        &[("a.md", &chunk, stored), ("b.md", &chunk, stored)],
    );
    let tight_total = BundleLimits {
        max_total_unpacked_bytes: 1_000,
        ..BundleLimits::default()
    };
    let err = SafeBundle::open(&total_path, dir.path(), tight_total)
        .await
        .expect_err("total bytes overflow must fail");
    assert_eq!(
        err.kind(),
        ErrorKind::PayloadTooLarge,
        "total unpacked overflow is 413"
    );

    // 3. Entry count ceiling.
    let count_path = dir.path().join("count.zip");
    write_zip_entries(
        &count_path,
        &[
            ("1.md", b"a", stored),
            ("2.md", b"b", stored),
            ("3.md", b"c", stored),
        ],
    );
    let tight_count = BundleLimits {
        max_entries: 2,
        ..BundleLimits::default()
    };
    let err = SafeBundle::open(&count_path, dir.path(), tight_count)
        .await
        .expect_err("entry count overflow must fail");
    assert_eq!(
        err.kind(),
        ErrorKind::PayloadTooLarge,
        "entry count overflow is 413"
    );
}

#[tokio::test]
async fn safe_bundle_enforces_nested_zip_depth_and_rejects_nul_text() {
    let dir = TestDir::new();
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);

    let make_nested_zip = |layers: usize| -> Vec<u8> {
        let mut inner = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut inner);
            w.start_file("page.md", stored).expect("start inner");
            w.write_all(b"# Hello").expect("write inner");
            w.finish().expect("finish inner");
        }
        let mut current = inner.into_inner();
        for layer in 0..layers {
            let mut outer = Cursor::new(Vec::new());
            {
                let mut w = zip::ZipWriter::new(&mut outer);
                w.start_file(format!("layer-{layer}.zip"), stored)
                    .expect("start outer");
                w.write_all(&current).expect("write outer");
                w.finish().expect("finish outer");
            }
            current = outer.into_inner();
        }
        current
    };

    let depth2 = dir.path().join("depth2.zip");
    std::fs::write(&depth2, make_nested_zip(2)).expect("write depth2");
    let ok = SafeBundle::open(&depth2, dir.path(), BundleLimits::default())
        .await
        .expect("nested depth 2 allowed");
    assert_eq!(ok.entries().len(), 1, "inner page discovered at depth 2");
    assert_eq!(
        ok.read_text(&ok.entries()[0], 1024)
            .await
            .expect("read text"),
        "# Hello",
        "inner text read cleanly"
    );

    let depth3 = dir.path().join("depth3.zip");
    std::fs::write(&depth3, make_nested_zip(3)).expect("write depth3");
    let err = SafeBundle::open(&depth3, dir.path(), BundleLimits::default())
        .await
        .expect_err("nested depth 3 must fail");
    assert_eq!(
        err.kind(),
        ErrorKind::BadRequest,
        "excessive nested ZIP depth is 400"
    );

    let nul_zip = dir.path().join("nul.zip");
    write_zip_entries(&nul_zip, &[("bad.md", b"hello\0world", stored)]);
    let bundle = SafeBundle::open(&nul_zip, dir.path(), BundleLimits::default())
        .await
        .expect("open zip with nul text");
    let err = bundle
        .read_text(&bundle.entries()[0], 1024)
        .await
        .expect_err("NUL text rejected");
    assert_eq!(err.kind(), ErrorKind::BadRequest, "NUL text is 400");
}

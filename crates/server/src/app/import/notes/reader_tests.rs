//! Tests of the readers of notes over a bundle: what one file that is no note of the
//! export does to the rest, and that every reader works off the runtime and within the
//! import's deadline.

use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use fvoci_model::new_id;
use zip::write::SimpleFileOptions;

use super::super::ImportOptions;
use super::super::bundle::SafeBundle;
use super::super::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use super::bear_apple::read_notes;
use super::evernote_enex::read_enex;
use super::google_keep::read_keep;
use super::outliners::read_outliner;
use super::pages::{Grouping, stage};
use super::{Exported, off_runtime};
use crate::app::slots::{Busy, Slots};
use crate::error::AppError;

/// A folder of its own for the files of a test, removed with it.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fvoci-notes-{}", new_id()));
        std::fs::create_dir_all(&path).expect("make the folder");
        Self(path)
    }

    /// A ZIP of `entries` in the folder, opened as the import opens one.
    async fn bundle(&self, entries: &[(&str, &[u8])]) -> SafeBundle {
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, stored).expect("start an entry");
            zip.write_all(bytes).expect("write an entry");
        }
        let path = self.0.join(format!("{}.zip", new_id()));
        let bytes = zip.finish().expect("finish the zip").into_inner();
        std::fs::write(&path, bytes).expect("write the zip");
        SafeBundle::open(&path, &self.0, BundleLimits::default())
            .await
            .expect("open the zip")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.0) {
            tracing::warn!(%error, "cannot remove a test's folder");
        }
    }
}

/// Within the import's time.
fn in_time() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

/// Whether `read` failed at the import's deadline.
fn is_late<T>(read: &Result<T, AppError>) -> bool {
    read.as_ref()
        .is_err_and(|error| error.to_string().contains("parse timeout"))
}

fn skipped(exported: &Exported) -> Vec<&str> {
    let skipped = exported.summary.skipped.iter();
    skipped.map(|one| one.item.as_str()).collect()
}

#[tokio::test]
async fn a_json_of_a_roam_zip_that_is_not_roams_is_passed_over() {
    let dir = TempDir::new();
    let page = br#"[{"title": "Kept", "children": [{"string": "text"}]}]"#;
    let bundle = dir
        .bundle(&[
            ("roam/graph.json", page.as_slice()),
            ("roam/settings.json", br#"{"theme": "dark"}"#),
            ("roam/deep.json", "[".repeat(200).as_bytes()),
        ])
        .await;
    let limits = BundleLimits::default();
    let exported = read_outliner(&bundle, ImportFormat::Roam, &limits, in_time())
        .await
        .expect("the export read without the two files");
    let titles: Vec<&str> = exported.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["Kept"]);
    let mut skipped = skipped(&exported);
    skipped.sort_unstable();
    assert_eq!(skipped, ["roam/deep.json", "roam/settings.json"]);
}

#[tokio::test]
async fn a_bear_info_json_too_deep_leaves_its_note_without_its_dates() {
    let dir = TempDir::new();
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let bundle = dir
        .bundle(&[
            ("Note.textbundle/text.md", b"# Note\n\ntext".as_slice()),
            ("Note.textbundle/info.json", deep.as_bytes()),
        ])
        .await;
    let limits = BundleLimits::default();
    let exported = read_notes(&bundle, ImportFormat::Bear, &limits, in_time())
        .await
        .expect("the backup read with its note");
    assert_eq!(exported.notes.len(), 1);
    assert_eq!(exported.notes[0].created, None);
    let warnings = &exported.summary.warnings;
    let told = warnings.iter().any(|warning| {
        warning.code == ImportWarningCode::UnsupportedEntrySkipped
            && warning.item == "Note.textbundle/info.json"
    });
    assert!(told, "{warnings:?}");
}

#[tokio::test]
async fn the_assets_of_a_textpack_at_the_top_are_files_of_its_note() {
    let dir = TempDir::new();
    let bundle = dir
        .bundle(&[
            (
                "text.md",
                b"# Note\n\n[read me](assets/readme.txt)".as_slice(),
            ),
            ("info.json", b"{}"),
            ("assets/readme.txt", b"a file the note shows"),
        ])
        .await;
    let limits = BundleLimits::default();
    let exported = read_notes(&bundle, ImportFormat::Bear, &limits, in_time())
        .await
        .expect("the TextPack read");
    let titles: Vec<&str> = exported.notes.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(titles, ["Note"], "the file is no note of its own");
    assert!(exported.assets.entry("assets/readme.txt").is_some());
}

#[tokio::test(flavor = "current_thread")]
async fn work_off_the_runtime_runs_on_a_thread_of_its_own_and_is_not_waited_for_past_its_time() {
    let limits = BundleLimits::default();
    let runtime = thread::current().id();
    let worker = off_runtime(&limits, in_time(), || Ok(thread::current().id()))
        .await
        .expect("done in time");
    assert_ne!(
        worker, runtime,
        "the work is not done on the runtime's thread"
    );
    // Work still going at the deadline: the import fails then, not when the work ends.
    let (release, held) = mpsc::channel::<()>();
    let started = Instant::now();
    let late = off_runtime(
        &limits,
        Instant::now() + Duration::from_millis(50),
        move || held.recv().map_err(AppError::internal),
    )
    .await;
    assert!(is_late(&late), "past its time");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "not waited for"
    );
    release.send(()).expect("release the work");
}

#[tokio::test(flavor = "current_thread")]
async fn work_left_running_past_its_deadline_holds_the_imports_slot_until_it_ends() {
    let (slots, limits) = (Slots::new(4), BundleLimits::default());
    let slot = slots.take("a").expect("a's slot");
    let (release, held) = mpsc::channel::<()>();
    let late = off_runtime(
        &limits,
        Instant::now() + Duration::from_millis(50),
        move || held.recv().map_err(AppError::internal),
    );
    assert!(is_late(&slot.hold(late).await), "past its time");
    assert_eq!(
        slots.take("a").err(),
        Some(Busy::User),
        "the work still going holds a's slot"
    );
    release.send(()).expect("release the work");
    let given_back = Instant::now() + Duration::from_secs(10);
    while slots.take("a").is_err() {
        assert!(Instant::now() < given_back, "the slot is given back");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn every_reader_is_refused_past_the_imports_deadline() {
    let dir = TempDir::new();
    let limits = BundleLimits::default();
    let late = Instant::now();
    let keep = br#"{"title": "n", "textContent": "x"}"#;
    let bundle = dir
        .bundle(&[("Takeout/Keep/n.json", keep.as_slice())])
        .await;
    assert!(is_late(&read_keep(&bundle, &limits, late).await), "keep");
    let bundle = dir
        .bundle(&[("Notes/a.md", b"# a\n\ntext".as_slice())])
        .await;
    let read = read_notes(&bundle, ImportFormat::AppleNotes, &limits, late).await;
    assert!(is_late(&read), "apple notes");
    let bundle = dir.bundle(&[("graph/pages/a.md", b"- a".as_slice())]).await;
    let read = read_outliner(&bundle, ImportFormat::Logseq, &limits, late).await;
    assert!(is_late(&read), "logseq");
    let enex = dir.path().join("notes.enex");
    let note = "<en-export><note><title>n</title><content><![CDATA[<en-note>x</en-note>]]></content></note></en-export>";
    std::fs::write(&enex, note).expect("write the .enex");
    assert!(is_late(&read_enex(&enex, &limits, late).await), "evernote");
    // The pages of an export read in time are laid out within the same deadline.
    let read = read_outliner(&bundle, ImportFormat::Logseq, &limits, in_time()).await;
    let exported = read.expect("read in time");
    let options = ImportOptions::default();
    let staged = stage(exported, None, Grouping::None, &limits, &options, late).await;
    assert!(is_late(&staged), "pages");
}

#[tokio::test]
async fn a_graph_is_refused_once_its_pages_together_hold_more_than_an_import_may() {
    // Each page of three million empty blocks fits what an import holds (each block is
    // taken at its own size); two of them do not, however they are split into pages.
    let page = "-\n".repeat(3_000_000);
    let dir = TempDir::new();
    let limits = BundleLimits::default();
    let one = dir.bundle(&[("graph/pages/a.md", page.as_bytes())]).await;
    let read = read_outliner(&one, ImportFormat::Logseq, &limits, in_time()).await;
    assert_eq!(read.expect("one page fits").notes.len(), 1);
    drop(one);
    let two = dir
        .bundle(&[
            ("graph/pages/a.md", page.as_bytes()),
            ("graph/pages/b.md", page.as_bytes()),
        ])
        .await;
    let read = read_outliner(&two, ImportFormat::Logseq, &limits, in_time()).await;
    let refused = read.expect_err("two pages are past what an import holds");
    assert_eq!(refused.status(), 413, "{refused}");
}

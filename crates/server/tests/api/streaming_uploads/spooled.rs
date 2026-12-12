//! An upload spooled to a temporary file (past one part, with no S3) leaves none behind
//! when its commit fails, whichever step fails, and holds it open no longer than it writes
//! to it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use fvoci_model::{BLOB_PART_BYTES, ContainerVisibility};

use super::{
    MIB, delete_and_purge, multipart_prefix, multipart_suffix, pattern, post_multipart_bytes,
    spawn_stream_upload, wait_until,
};
use crate::common::{Setup, TEST_WORKSPACE_ID, TestServer};

/// The temporary files the uploads streaming now are spooled to.
fn spooled(ts: &TestServer) -> Vec<PathBuf> {
    std::fs::read_dir(ts.app.config().tmp_dir().join("blob-streams"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect()
}

/// How many of this process's open files are the file at `path`.
#[cfg(target_os = "linux")]
fn opened(path: &Path) -> usize {
    std::fs::read_dir("/proc/self/fd")
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|target| target == path))
        .count()
}

#[tokio::test]
async fn a_spooled_upload_whose_commit_finds_its_bytes_and_fails_leaves_no_temporary_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let kept = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let gone = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    // The bytes stored once: the commit of the second upload of them finds their blob.
    let data = pattern(BLOB_PART_BYTES + MIB, 9);
    post_multipart_bytes(&ts.client, &kept.id, "first.bin", data.clone())
        .await
        .check_created();
    assert_eq!(
        spooled(&ts),
        Vec::<PathBuf>::new(),
        "the first upload's file is gone"
    );

    let (tx, upload) = spawn_stream_upload(&ts.client, &gone.id);
    tx.send(Ok(Bytes::from(multipart_prefix("second.bin"))))
        .await
        .expect("prefix sent");
    tx.send(Ok(Bytes::from(data))).await.expect("bytes sent");
    wait_until(async || !spooled(&ts).is_empty()).await;
    assert_eq!(spooled(&ts).len(), 1, "a part past the first is spooled");
    // The board goes while the upload streams: the file the commit records has no place.
    delete_and_purge(&ts, &gone.id).await;
    tx.send(Ok(Bytes::from(multipart_suffix())))
        .await
        .expect("suffix sent");
    drop(tx);

    let answered = upload.await.expect("the upload answers");
    assert!(
        !answered.status.is_success(),
        "a file of a board purged is refused: {}",
        answered.status
    );
    assert_eq!(
        spooled(&ts),
        Vec::<PathBuf>::new(),
        "the commit that failed left its temporary file"
    );
    ts.teardown().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_spooled_upload_closes_its_temporary_file_once_all_of_its_bytes_are_there() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    let (tx, upload) = spawn_stream_upload(&ts.client, &board.id);
    tx.send(Ok(Bytes::from(multipart_prefix("closed.bin"))))
        .await
        .expect("prefix sent");
    let data = pattern(BLOB_PART_BYTES + MIB, 10);
    tx.send(Ok(Bytes::from(data))).await.expect("bytes sent");
    wait_until(async || !spooled(&ts).is_empty()).await;
    let part = spooled(&ts).first().map(std::fs::canonicalize);
    let part = part
        .expect("a part past the first is spooled")
        .expect("its path");
    assert_eq!(opened(&part), 1, "the file is written as the bytes come");
    // The commit waits to mark the blob's place, with all of the bytes in the file.
    let held = crate::search_bounds::hold(&ts, "loose_objects").await;
    tx.send(Ok(Bytes::from(multipart_suffix())))
        .await
        .expect("suffix sent");
    drop(tx);

    let closed = tokio::time::timeout(Duration::from_secs(3), async {
        while opened(&part) > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the file stays open while its commit waits");
    assert!(
        part.exists(),
        "the commit waits still, its file not yet written"
    );
    held.await.expect("the table is let go");
    upload.await.expect("the upload answers").check_created();
    assert_eq!(
        spooled(&ts),
        Vec::<PathBuf>::new(),
        "the file is gone once written"
    );
    ts.teardown().await;
}

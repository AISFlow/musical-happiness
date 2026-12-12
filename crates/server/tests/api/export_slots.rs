//! A container's export holds its export slot until its file is gone: its writer owns
//! the slot while the archive is written, and lets it go only once a writer that was
//! dropped has ended its step and removed the file.

use std::time::Duration;

use fvoci_server::app::{ArchiveStep, Release};

use crate::common::{Setup, TEST_WORKSPACE_ID};
use crate::export::board_with_card;
use crate::personal_export_runs::{exports_being_written, no_exports_left, slots_come_back};

/// An export dropped while a write to its archive is blocked, as when its client goes
/// away, holds its file and its slot until the write ends, then lets both go. Before,
/// the slot was the handler's and went with the request, while the write went on.
#[tokio::test]
async fn an_export_dropped_during_a_blocked_write_holds_its_slot_until_its_file_is_gone() {
    let ts = Setup::native().start().await.init_basic().await;
    let me = ts.client.me().await.id;
    let other = ts.client2.me().await.id;
    let board = board_with_card(&ts, TEST_WORKSPACE_ID).await;

    let (reached, go) = ts.app.pause_export_archive(ArchiveStep::Write);
    let slot = ts.app.start_export(&me).expect("the export's slot");
    let app = ts.app.clone();
    let export = tokio::spawn(async move {
        app.export_archive_holding(&board.workspace_id, &[board.id], Some(slot))
            .await
            .map(drop)
    });
    reached.await.expect("the first write is reached");
    export.abort();
    assert!(
        export
            .await
            .expect_err("the export is dropped")
            .is_cancelled(),
        "the export was dropped where it waited"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        exports_being_written(&ts.app).len(),
        1,
        "the file stays while the write is blocked"
    );
    assert!(
        ts.app.start_export(&me).is_err(),
        "the member's export slot is held while the write is blocked"
    );
    go.send(Release::Go).expect("the write goes on");
    no_exports_left(&ts.app).await;
    slots_come_back(&ts, &me, &other).await;
    ts.teardown().await;
}

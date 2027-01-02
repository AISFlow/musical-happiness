//! What a job makes of a file whose object the file storage does not have.

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::{User, new_id};
use fvoci_store::dav::PutEmptyDav;
use fvoci_store::paper::{ClaimedIngestJob, IngestJobKind};

use super::*;

/// The object of the file as it is now is asked for again, as one not seen yet; a job for
/// the file as it was before is stale, whatever the storage holds.
#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn a_file_whose_object_is_not_there_is_read_again_later() {
    App::with_test_upload_org(1, |app| async move {
        let store = app.store();
        let mut user = User {
            id: new_id(),
            username: "reader".to_owned(),
            email: "reader@sample.com".to_owned(),
            ..User::default()
        };
        store.create_user(&mut user).await.expect("a user");
        let organization = app.organization().await.expect("the test's organization");
        let root = store.ensure_workspace_root(&organization.default_workspace_id, &user.id);
        let root = root.await.expect("the root of the workspace's tree");
        // A file of no bytes has a blob and no object: given a size, its object is missing.
        let put = store.put_dav_empty_resource(PutEmptyDav {
            parent_id: &root.id,
            name: "paper.pdf",
            content_type: "application/pdf",
            actor_id: &user.id,
            mtime: None,
            reservation: None,
            complete_upload: None,
            guard: DavWriteGuard::default(),
        });
        let node = put.await.expect("a file").node;
        let sized = store.execute_unchecked(
            "UPDATE dav_nodes SET size = 9 WHERE size = 0 AND kind = 'resource'",
        );
        assert_eq!(sized.await.expect("the file has a size"), 1);

        let mut job = ClaimedIngestJob {
            id: new_id(),
            org_id: organization.id,
            dav_node_id: node.id,
            node_etag: node.etag,
            job_kind: IngestJobKind::Extract,
            attempts: 1,
            max_attempts: 3,
        };
        let blob_id = node.blob_id.expect("the blob of the file");
        match run_extract_job(&app, &job).await {
            JobResult::Retry(reason) => assert_eq!(reason, format!("blob {blob_id} not found")),
            _ => panic!("the file as it is now is tried again"),
        }
        job.node_etag = "before".to_owned();
        let before = run_extract_job(&app, &job).await;
        assert!(matches!(before, JobResult::Stale), "the file moved on");
    })
    .await;
}

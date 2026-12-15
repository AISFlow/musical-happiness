//! PostgreSQL-backed unit tests for `verify_checksum_before_flush` idle-timeout spool
//! cleanup and shared test-organization helper for upload/WebDAV timeout tests.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use fvoci_model::{BLOB_PART_BYTES, Sha256Digest, Upload, UploadPurpose, Workspace, new_id};
use fvoci_store::Store;
use fvoci_store::testing::TestDatabase;

use crate::app::App;
use crate::config::{Configuration, S3Config};
use crate::storage::FileBackend;

impl App {
    /// Runs `test` against an isolated PostgreSQL database and local file backend with one
    /// organization whose large-upload concurrency caps equal `large_slots`.
    pub(crate) async fn with_test_upload_org<F, Fut>(large_slots: u32, test: F)
    where
        F: FnOnce(Self) -> Fut,
        Fut: Future<Output = ()>,
    {
        Self::with_test_upload_org_backend(large_slots, None, test).await;
    }

    /// Runs `test` against an isolated PostgreSQL database and custom S3 file backend with
    /// one organization whose large-upload concurrency caps equal `large_slots`.
    pub(crate) async fn with_test_upload_org_s3<F, Fut>(large_slots: u32, s3: S3Config, test: F)
    where
        F: FnOnce(Self) -> Fut,
        Fut: Future<Output = ()>,
    {
        Self::with_test_upload_org_backend(large_slots, Some(s3), test).await;
    }

    async fn with_test_upload_org_backend<F, Fut>(large_slots: u32, s3: Option<S3Config>, test: F)
    where
        F: FnOnce(Self) -> Fut,
        Fut: Future<Output = ()>,
    {
        let database = TestDatabase::create().await;
        let dir = std::env::temp_dir().join(format!("fvoci-upload-unit-{}", new_id()));
        std::fs::create_dir_all(&dir).expect("create unit scratch dir");

        let mut config = Configuration {
            database_connection: database.database_connection().to_owned(),
            file_storage_path: dir.join("uploads").display().to_string(),
            uploads: crate::config::UploadSettings {
                max_concurrent_large_uploads: large_slots,
                max_concurrent_large_uploads_per_org: large_slots,
                ..crate::config::UploadSettings::default()
            },
            ..Configuration::default()
        };
        if let Some(s3_cfg) = s3 {
            config.file_storage = "s3".to_owned();
            config.file_storage_s3 = s3_cfg;
        }
        let (settings, _) = config.check().expect("valid test config");

        let store = Store::connect(&settings.config().database_connection)
            .await
            .expect("connect test store");
        let _org_id = store
            .create_organization(
                "",
                &Workspace {
                    id: new_id(),
                    ..Workspace::default()
                },
            )
            .await
            .expect("create test org");
        let files = FileBackend::from_config(settings.config()).expect("open file backend");
        let app = Self::new(settings, store, files)
            .expect("construct test app")
            .instance_org()
            .await
            .expect("load test instance org")
            .expect("test org exists");

        test(app.clone()).await;

        app.store().close().await;
        database.remove().await;
        std::fs::remove_dir_all(&dir).expect("remove unit scratch dir");
    }

    /// Returns the organization's currently reserved logical storage bytes.
    pub(crate) async fn test_reserved_storage_bytes(&self) -> i64 {
        self.store()
            .org_storage_counters()
            .await
            .expect("org storage counters")
            .reserved_bytes
    }
}

fn verify_spool_entries(tmp_dir: &Path) -> Vec<PathBuf> {
    let dir = tmp_dir.join("tus-verify");
    match std::fs::read_dir(&dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Ok(entries) => entries.map(|e| e.expect("dir entry").path()).collect(),
        Err(err) => panic!("list {}: {err}", dir.display()),
    }
}

#[tokio::test]
#[ignore = "needs PostgreSQL: cargo xtask test runs it"]
async fn verify_checksum_idle_timeout_unlinks_spooled_verify_file() {
    App::with_test_upload_org(2, |app| async move {
        let upload_id = new_id();
        let lease = new_id();
        let upload = Upload {
            id: upload_id.clone(),
            user_id: new_id(),
            purpose: UploadPurpose::File,
            container_id: new_id(),
            workspace_id: new_id(),
            name: "big.bin".to_owned(),
            size: i64::try_from(BLOB_PART_BYTES + 2 * 1024 * 1024).expect("fits i64"),
            offset: 0,
            content_type: "application/octet-stream".to_owned(),
            created_at: 0,
            expires_at: i64::MAX,
            closed_at: None,
            multipart_id: String::new(),
            path: String::new(),
            blob_id: None,
            reservation_id: None,
            sha256_state: None,
            part_etags: Vec::new(),
            staged_tail_bytes: 0,
            patching: true,
            patching_since: None,
            patch_lease: Some(lease.clone()),
            tail_lease: None,
            tail_sha256: None,
            completed_file_id: String::new(),
            client_mtime: None,
        };

        // Emit > 10 MiB to force disk spooling, then stall until idle timeout fires.
        let oversized_chunk = Bytes::from(vec![0x5Au8; BLOB_PART_BYTES + 4096]);
        let stalled = stream::once(async move { Ok::<Bytes, std::io::Error>(oversized_chunk) })
            .chain(stream::pending());
        let mut pinned = Box::pin(stalled);

        let err = app
            .verify_checksum_before_flush_with_timeout(
                &upload,
                &lease,
                u64::try_from(upload.size).expect("positive"),
                Sha256Digest::from([0_u8; 32]),
                &mut pinned,
                Duration::from_millis(50),
            )
            .await
            .err()
            .expect("stalled stream must time out");
        assert_eq!(err.status(), 400, "idle timeout returns 400: {err}");

        let gone = tokio::time::timeout(Duration::from_secs(2), async {
            while !verify_spool_entries(&app.config().tmp_dir()).is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            gone.is_ok(),
            "tus-verify spool file must be removed on idle timeout: {:?}",
            verify_spool_entries(&app.config().tmp_dir())
        );
    })
    .await;
}

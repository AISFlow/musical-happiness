//! A seal names versions of files, and the store reads those versions alone: whether
//! each is still kept when the seal is made, and where its bytes are when it is
//! checked (`wiki_seals::bytes`), a version's own path before that of its file.

use std::collections::BTreeMap;

use fvoci_model::new_id;
use fvoci_model::wiki_seal::SealedAttachment;
use fvoci_store::VersionAdded;
use fvoci_store::wiki_seals::{CreateSealOutcome, NewRevisionSeal, SealedBytes};

use crate::common::{self, TestStore};
use crate::wiki_seals::{create_wiki_page_v1, file_record};

const VERSIONS: &str = "SELECT version, path FROM file_versions WHERE file_id = $1::uuid";
const FILE: &str = "SELECT version, path FROM files WHERE id = $1::uuid";

/// The paths of the file `file_id` by version, as `statement` reads them.
async fn paths(test: &TestStore, statement: &'static str, file_id: &str) -> BTreeMap<i64, String> {
    let mut conn = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::query_as(statement)
        .bind(file_id)
        .fetch_all(&mut conn)
        .await
        .expect("the versions are read")
        .into_iter()
        .collect()
}

#[tokio::test]
async fn a_seal_reads_the_versions_it_names_and_no_other() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sealer").await;
    let (wiki_id, page_id, version) =
        create_wiki_page_v1(&test, &test.workspace_id, &user_id, "Assay Wiki", "assay").await;
    let record = file_record(&wiki_id, "7assay.csv");
    test.save_file_record(&record)
        .await
        .expect("a file of the wiki");
    for (base, upload) in [(1, "7assay-2.csv"), (2, "7assay-3.csv")] {
        test.save_file_record(&file_record(&wiki_id, upload))
            .await
            .expect("an upload");
        let added = test
            .add_file_version(&wiki_id, "7assay.csv", base, upload, &user_id)
            .await
            .expect("a version");
        assert!(matches!(added, VersionAdded::Written(_)), "{added:?}");
    }
    let sealing = |file_version: i64| SealedAttachment {
        name: "7assay.csv".to_owned(),
        file_id: record.id.clone(),
        file_version,
        blob_id: None,
        sha256: fvoci_model::sha256_hex(b"assay"),
    };
    let seal = async |attachment: SealedAttachment| {
        test.create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &fvoci_model::sha256_hex(b"assay"),
            attachments: std::slice::from_ref(&attachment),
            sealed_by: &user_id,
            sealed_at: 1_765_000_000_000,
            note: "",
        })
        .await
        .expect("the seal is asked for")
    };
    assert!(
        matches!(
            seal(sealing(9)).await,
            CreateSealOutcome::AttachmentsChanged
        ),
        "a version the file never had is not kept"
    );
    assert!(
        matches!(seal(sealing(2)).await, CreateSealOutcome::Created(_)),
        "an earlier version is kept among the file's versions"
    );

    let (of_versions, of_file) = (
        paths(&test, VERSIONS, &record.id).await,
        paths(&test, FILE, &record.id).await,
    );
    let sealed: Vec<SealedAttachment> = [1, 2, 3, 9].into_iter().map(sealing).collect();
    let expected: Vec<SealedBytes> = sealed
        .iter()
        .map(|attachment| {
            of_versions
                .get(&attachment.file_version)
                .or_else(|| of_file.get(&attachment.file_version))
                .map_or(SealedBytes::Missing, |path| {
                    SealedBytes::Loose(path.clone())
                })
        })
        .collect();
    assert_eq!(
        expected
            .iter()
            .filter(|place| **place == SealedBytes::Missing)
            .count(),
        1,
        "three versions are kept: {of_versions:?}, {of_file:?}"
    );
    assert_eq!(
        test.sealed_attachment_bytes(&sealed)
            .await
            .expect("the bytes are looked for"),
        expected
    );
    test.teardown().await;
}

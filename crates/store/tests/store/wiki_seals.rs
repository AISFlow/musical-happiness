//! Store tests for immutable ELN wiki revision seals, reviewer/PI counter-signs,
//! immutability trigger matrix (refusing UPDATE/DELETE while permitting PIPA org cascade),
//! pruning protection for sealed revisions and sealed file versions, a prune racing a
//! seal, and the per-page cap.

use std::time::Duration;

use fvoci_model::wiki_seal::{MAX_SEALS_PER_PAGE, SealedAttachment};
use fvoci_model::{
    Block, BlockPatch, BlockType, Body, BodyChange, Container, ContainerKind, ContainerVisibility,
    FileRecord, new_id, sha256_hex,
};
use fvoci_store::wiki_seals::{
    AddSignOffOutcome, CreateSealOutcome, NewRevisionSeal, NewSealSignOff,
};
use fvoci_store::{Store, StoreError, VersionAdded};
use sqlx::postgres::PgConnection;
use sqlx::types::Uuid;

use crate::common;

fn doc_body(text: &str) -> Body {
    Body::from_stored(serde_json::json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    }))
}

fn is_restrict_violation(err: &StoreError) -> bool {
    match err {
        StoreError::Database(db) => db
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::code)
            .is_some_and(|code| code == "23001"),
        _ => false,
    }
}

pub(crate) async fn create_wiki_page_v1(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    title: &str,
    body_text: &str,
) -> (String, String, i64) {
    let mut wiki = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: title.to_owned(),
        ..Container::default()
    };
    store
        .insert_container_with_admin(&mut wiki, user_id)
        .await
        .expect("wiki created");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Protocol 1".to_owned(),
        body: Some(doc_body(body_text)),
        ..Block::default()
    };
    common::insert_blocks(store, std::slice::from_mut(&mut page), user_id).await;
    let version = store
        .keep_body_version(&page.id)
        .await
        .expect("keep version 1")
        .expect("version 1 created");
    (wiki.id, page.id, version)
}

/// A file of the wiki `wiki_id` stored as `stored_name`, at its first version.
pub(crate) fn file_record(wiki_id: &str, stored_name: &str) -> FileRecord {
    FileRecord {
        id: new_id(),
        container_id: wiki_id.to_owned(),
        stored_name: stored_name.to_owned(),
        created_at: 1,
        path: format!("boards/{wiki_id}/{stored_name}"),
        name: "assay.csv".to_owned(),
        extension: ".csv".to_owned(),
        size: 7,
        ..FileRecord::default()
    }
}

/// Stores a file of the wiki `wiki_id` and answers it as a seal names it: its first
/// version, outside the blob store.
async fn a_file_to_seal(store: &Store, wiki_id: &str, stored_name: &str) -> SealedAttachment {
    let record = file_record(wiki_id, stored_name);
    store
        .save_file_record(&record)
        .await
        .expect("a file of the wiki is stored");
    SealedAttachment {
        name: stored_name.to_owned(),
        file_id: record.id,
        file_version: 1,
        blob_id: None,
        sha256: sha256_hex(stored_name.as_bytes()),
    }
}

/// Seeds one row each of `wiki_revision_seals`, `wiki_revision_seal_files` and
/// `wiki_revision_seal_signoffs` in `store`'s organization for
/// `what_two_organizations_store_stays_apart_in_every_table`.
pub(crate) async fn seed_for_tenancy(store: &Store, workspace_id: &str, user_id: &str) {
    let (wiki_id, page_id, version) = create_wiki_page_v1(
        store,
        workspace_id,
        user_id,
        "ELN Tenancy Wiki",
        "Initial experimental observation.",
    )
    .await;
    let attachment = a_file_to_seal(store, &wiki_id, "7observation.csv").await;
    let seal_id = new_id();
    let digest = sha256_hex(b"Initial experimental observation.");
    let outcome = store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &seal_id,
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachments: std::slice::from_ref(&attachment),
            sealed_by: user_id,
            sealed_at: 1000,
            note: "Initial seal",
        })
        .await
        .expect("seal stored");
    assert!(
        matches!(outcome, CreateSealOutcome::Created(_)),
        "expected Created, got {outcome:?}"
    );
    let signoff = store
        .add_wiki_revision_seal_signoff(&NewSealSignOff {
            id: &new_id(),
            seal_id: &seal_id,
            reviewer_id: user_id,
            signed_at: 2000,
            note: "PI verified",
        })
        .await
        .expect("signoff stored");
    assert!(
        matches!(signoff, AddSignOffOutcome::Signed(_)),
        "expected Signed, got {signoff:?}"
    );
}

async fn assert_seal_and_signoff_immutable(org_store: &Store, seal_id: &str, signoff_id: &str) {
    for refused in [
        format!("UPDATE wiki_revision_seal_files SET file_version = 2 WHERE seal_id = '{seal_id}'"),
        format!("DELETE FROM wiki_revision_seal_files WHERE seal_id = '{seal_id}'"),
    ] {
        let error = org_store
            .execute_unchecked(&refused)
            .await
            .expect_err("a sealed file version's row must stay as it is");
        assert!(
            is_restrict_violation(&error),
            "expected 23001, got {error:?}"
        );
    }
    let upd_seal = org_store
        .execute_unchecked(&format!(
            "UPDATE wiki_revision_seals SET note = 'tampered' WHERE id = '{seal_id}'"
        ))
        .await
        .expect_err("UPDATE on sealed row must be refused");
    assert!(
        is_restrict_violation(&upd_seal),
        "expected 23001, got {upd_seal:?}"
    );
    let del_seal = org_store
        .execute_unchecked(&format!(
            "DELETE FROM wiki_revision_seals WHERE id = '{seal_id}'"
        ))
        .await
        .expect_err("DELETE on sealed row while org exists must be refused");
    assert!(
        is_restrict_violation(&del_seal),
        "expected 23001, got {del_seal:?}"
    );
    let upd_sign = org_store
        .execute_unchecked(&format!(
            "UPDATE wiki_revision_seal_signoffs SET note = 'tampered' WHERE id = '{signoff_id}'"
        ))
        .await
        .expect_err("UPDATE on sign-off row must be refused");
    assert!(
        is_restrict_violation(&upd_sign),
        "expected 23001, got {upd_sign:?}"
    );
    let del_sign = org_store
        .execute_unchecked(&format!(
            "DELETE FROM wiki_revision_seal_signoffs WHERE id = '{signoff_id}'"
        ))
        .await
        .expect_err("DELETE on sign-off row while org exists must be refused");
    assert!(
        is_restrict_violation(&del_sign),
        "expected 23001, got {del_sign:?}"
    );
}

async fn erase_organization_for_pipa(test: &common::TestStore, org_id: &str) {
    let steps = [
        format!("UPDATE organizations SET default_workspace_id = NULL WHERE id = '{org_id}'"),
        format!("DELETE FROM blocks WHERE org_id = '{org_id}'"),
        format!("DELETE FROM containers WHERE org_id = '{org_id}'"),
        format!("DELETE FROM workspaces WHERE org_id = '{org_id}'"),
        format!("DELETE FROM organizations WHERE id = '{org_id}'"),
    ];
    for sql in steps {
        test.system()
            .execute_unchecked(&sql)
            .await
            .expect("PIPA org cascade erasure step must succeed");
    }
}

#[tokio::test]
async fn trigger_matrix_blocks_update_and_delete_but_allows_pipa_org_cascade() {
    let test = common::setup().await;
    let (org_id, workspace_id) = common::organization(&test, "ELN Lab").await;
    let org_store = test.for_org(&org_id).expect("org store");
    let author_id = common::user(&org_store, "researcher").await;
    let pi_id = common::user(&org_store, "pi_reviewer").await;

    let (wiki_id, page_id, version) = create_wiki_page_v1(
        &org_store,
        &workspace_id,
        &author_id,
        "Lab Notebook",
        "Measurement 42.0",
    )
    .await;
    let attachment = a_file_to_seal(&org_store, &wiki_id, "7calibration.csv").await;

    let seal_id = new_id();
    let digest = sha256_hex(b"Measurement 42.0");
    let created = org_store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &seal_id,
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachments: std::slice::from_ref(&attachment),
            sealed_by: &author_id,
            sealed_at: 1_765_000_000_000,
            note: "Signed lab run",
        })
        .await
        .expect("seal created");
    assert!(
        matches!(created, CreateSealOutcome::Created(_)),
        "expected Created, got {created:?}"
    );

    let dup = org_store
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version,
            content_sha256: &digest,
            attachments: &[],
            sealed_by: &author_id,
            sealed_at: 1_765_000_000_001,
            note: "Dup",
        })
        .await
        .expect("dup returns AlreadySealed");
    assert_eq!(dup, CreateSealOutcome::AlreadySealed, "duplicate seal");

    let signoff_id = new_id();
    let signed = org_store
        .add_wiki_revision_seal_signoff(&NewSealSignOff {
            id: &signoff_id,
            seal_id: &seal_id,
            reviewer_id: &pi_id,
            signed_at: 1_765_000_005_000,
            note: "Checked calibration",
        })
        .await
        .expect("signoff created");
    assert!(
        matches!(signed, AddSignOffOutcome::Signed(_)),
        "expected Signed, got {signed:?}"
    );

    assert_seal_and_signoff_immutable(&org_store, &seal_id, &signoff_id).await;

    // 5. PIPA statutory organization cascade erasure MUST succeed and remove both rows.
    erase_organization_for_pipa(&test, &org_id).await;

    let remaining_seals: i64 = test
        .system()
        .count_rows("wiki_revision_seals")
        .await
        .expect("count seals");
    let remaining_signoffs: i64 = test
        .system()
        .count_rows("wiki_revision_seal_signoffs")
        .await
        .expect("count signoffs");
    let remaining_files: i64 = test
        .system()
        .count_rows("wiki_revision_seal_files")
        .await
        .expect("count sealed file versions");
    assert_eq!(remaining_seals, 0, "cascaded seal removed");
    assert_eq!(remaining_signoffs, 0, "cascaded signoff removed");
    assert_eq!(remaining_files, 0, "cascaded sealed file version removed");

    test.teardown().await;
}

#[tokio::test]
async fn sealed_body_versions_are_never_pruned_by_count_or_byte_limits() {
    let test = common::setup().await;
    test.set_body_versions_kept(2);
    test.set_body_versions_max_bytes(200);
    let user_id = common::user(&test, "pruner").await;
    let mut wiki = Container {
        id: new_id(),
        workspace_id: test.workspace_id.clone(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Wiki,
        title: "ELN Prune Guard".to_owned(),
        ..Container::default()
    };
    test.insert_container_with_admin(&mut wiki, &user_id)
        .await
        .expect("wiki");
    let mut page = Block {
        id: new_id(),
        container_id: wiki.id.clone(),
        block_type: BlockType::Page,
        title: "Page".to_owned(),
        body: Some(doc_body("v1 sealed content")),
        ..Block::default()
    };
    common::insert_blocks(&test, std::slice::from_mut(&mut page), &user_id).await;
    let v1 = test
        .keep_body_version(&page.id)
        .await
        .expect("keep v1")
        .expect("v1");
    let digest = sha256_hex(b"v1 sealed content");
    let sealed = test
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki.id,
            block_id: &page.id,
            version: v1,
            content_sha256: &digest,
            attachments: &[],
            sealed_by: &user_id,
            sealed_at: 1000,
            note: "Protected",
        })
        .await
        .expect("seal v1");
    assert!(
        matches!(sealed, CreateSealOutcome::Created(_)),
        "expected Created, got {sealed:?}"
    );

    // Write 4 more large revisions to trigger both count (kept=2) and byte-budget pruning.
    for idx in 2..=5 {
        let big = format!("v{idx} {}", "x".repeat(300));
        test.patch_block(
            &page.id,
            &BlockPatch {
                body: BodyChange::Set(doc_body(&big)),
                ..BlockPatch::default()
            },
            &user_id,
        )
        .await
        .expect("patch body");
    }

    let kept = test.body_versions(&page.id).await.expect("list versions");
    assert!(
        kept.iter().any(|v| v.version == v1),
        "sealed revision v1 must survive count and byte-budget pruning: {kept:?}"
    );
    assert!(
        test.body_version(&page.id, v1)
            .await
            .expect("read v1")
            .is_some(),
        "sealed revision v1 body remains readable"
    );

    test.teardown().await;
}

/// A file version a seal names stays past the count kept, and the prune finds it by
/// the key of `wiki_revision_seal_files` through the store's own role, behind the wall:
/// by equality on the key, never by reading every organization's seals (no operator of
/// jsonb is leakproof, so the wall keeps an index from answering one).
#[tokio::test]
async fn a_prune_finds_a_sealed_file_version_by_its_key_behind_the_wall() {
    let test = common::setup().await;
    test.set_file_versions_kept(1);
    let user_id = common::user(&test, "sealer").await;
    let (wiki_id, page_id, v1) =
        create_wiki_page_v1(&test, &test.workspace_id, &user_id, "Assay Wiki", "assay").await;
    let sealed = a_file_to_seal(&test, &wiki_id, "7assay.csv").await;
    let outcome = test
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version: v1,
            content_sha256: &sha256_hex(b"assay"),
            attachments: std::slice::from_ref(&sealed),
            sealed_by: &user_id,
            sealed_at: 1_765_000_000_000,
            note: "",
        })
        .await
        .expect("the seal");
    assert!(
        matches!(outcome, CreateSealOutcome::Created(_)),
        "expected Created, got {outcome:?}"
    );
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
    let kept = async || -> Vec<i64> {
        let versions = test.file_versions(&wiki_id, "7assay.csv").await;
        versions
            .expect("the versions")
            .iter()
            .map(|v| v.version)
            .collect()
    };
    assert_eq!(
        kept().await,
        [3, 1],
        "the sealed version stays, the other goes"
    );

    // The prune of a write at version 3 again: only the sealed version is under it.
    let plan = test
        .plan_of_a_prune(&sealed.file_id, 2)
        .await
        .expect("the plan");
    let shown = plan.join("\n");
    let key = plan
        .iter()
        .position(|line| line.contains("using wiki_revision_seal_files_pkey on"))
        .unwrap_or_else(|| panic!("the key of the sealed versions is read:\n{shown}"));
    let condition = plan.get(key + 1).map_or("", String::as_str);
    assert!(
        condition.contains("Index Cond")
            && condition.contains("org_id = file_versions.org_id")
            && condition.contains("file_id = ")
            && condition.contains("file_version = file_versions.version"),
        "the key is asked by the organization, the file and its version:\n{shown}"
    );
    assert!(
        !shown.contains("Seq Scan on wiki_revision_seal") && !shown.contains("wiki_revision_seals"),
        "no seal is read past the key:\n{shown}"
    );
    assert_eq!(kept().await, [3, 1], "the prune that was planned kept it");
    test.teardown().await;
}

/// A seal of the version a keeper prunes, both at once: the seal holds the wiki, as
/// every prune does, from before it looks at the version until it commits. Here the
/// seal is stopped at its insert (another transaction holds the same version's key),
/// the keeper comes then and waits for the seal, and prunes after it, seeing it: the
/// sealed version stays. Without the seal holding the wiki the keeper prunes the
/// version under the seal being made, and the seal can never be verified.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_prune_waits_for_a_seal_being_made_and_keeps_its_version() {
    let test = common::setup().await;
    test.set_body_versions_kept(1);
    let user_id = common::user(&test, "sealer").await;
    let (wiki_id, page_id, v1) = create_wiki_page_v1(
        &test,
        &test.workspace_id,
        &user_id,
        "Race Wiki",
        "the version both want",
    )
    .await;
    let mut watcher = common::connect_past_the_store(&test.database_connection()).await;
    let mut blocker = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::raw_sql("BEGIN")
        .execute(&mut blocker)
        .await
        .expect("the blocker begins");
    sqlx::query(
        "INSERT INTO wiki_revision_seals \
         (id, wiki_id, block_id, version, content_sha256, sealed_by, sealed_at) \
         VALUES ($1, $2, $3, $4, repeat('b', 64), $5, now())",
    )
    .bind(Uuid::parse_str(&new_id()).expect("an identifier"))
    .bind(Uuid::parse_str(&wiki_id).expect("the wiki"))
    .bind(Uuid::parse_str(&page_id).expect("the page"))
    .bind(v1)
    .bind(Uuid::parse_str(&user_id).expect("the user"))
    .execute(&mut blocker)
    .await
    .expect("the blocker holds the version's key, uncommitted");

    let sealer = test.store.clone();
    let (seal_wiki, seal_page, seal_user) = (wiki_id.clone(), page_id.clone(), user_id.clone());
    let seal = tokio::spawn(async move {
        sealer
            .create_wiki_revision_seal(&NewRevisionSeal {
                id: &new_id(),
                wiki_id: &seal_wiki,
                block_id: &seal_page,
                version: v1,
                content_sha256: &sha256_hex(b"the version both want"),
                attachments: &[],
                sealed_by: &seal_user,
                sealed_at: 1_765_000_000_000,
                note: "",
            })
            .await
    });
    let sealing = blocked_backends(&mut watcher, 1, || seal.is_finished()).await;
    assert_eq!(sealing, 1, "the seal waits at its insert, holding the wiki");

    let keeper_store = test.store.clone();
    let (keep_page, keep_user) = (page_id.clone(), user_id.clone());
    let keeper = tokio::spawn(async move {
        let next = BlockPatch {
            body: BodyChange::Set(doc_body("a newer version")),
            ..BlockPatch::default()
        };
        keeper_store
            .patch_block(&keep_page, &next, &keep_user)
            .await?;
        keeper_store.keep_body_version(&keep_page).await
    });
    let waiting = blocked_backends(&mut watcher, 2, || keeper.is_finished()).await;
    assert_eq!(waiting, 2, "the keeper waits for the seal's wiki");

    sqlx::raw_sql("ROLLBACK")
        .execute(&mut blocker)
        .await
        .expect("the blocker lets the key go");
    let outcome = seal.await.expect("the seal task").expect("the seal");
    assert!(
        matches!(outcome, CreateSealOutcome::Created(_)),
        "expected Created, got {outcome:?}"
    );
    keeper
        .await
        .expect("the keeper task")
        .expect("the newer version is kept");
    assert!(
        test.body_version(&page_id, v1)
            .await
            .expect("read v1")
            .is_some(),
        "the sealed version survives the prune that raced its seal"
    );
    test.teardown().await;
}

/// How many backends wait for a lock, once `want` do, the store's task is done, or ten
/// seconds pass.
async fn blocked_backends(
    watcher: &mut PgConnection,
    want: i64,
    finished: impl Fn() -> bool,
) -> i64 {
    let mut blocked = 0;
    for _ in 0..1000 {
        blocked = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
             WHERE datname = current_database() AND cardinality(pg_blocking_pids(pid)) > 0",
        )
        .fetch_one(&mut *watcher)
        .await
        .expect("the backends waiting");
        if blocked >= want || finished() {
            return blocked;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    blocked
}

/// A page holds at most [`MAX_SEALS_PER_PAGE`] seals; they are listed newest first, a
/// page at a time below a version, each with its counter-signs.
#[tokio::test]
async fn a_page_holds_a_bounded_number_of_seals_listed_a_page_at_a_time() {
    let test = common::setup().await;
    let user_id = common::user(&test, "sealer").await;
    let (wiki_id, page_id, v1) =
        create_wiki_page_v1(&test, &test.workspace_id, &user_id, "Cap Wiki", "body").await;
    let held = usize::try_from(MAX_SEALS_PER_PAGE).expect("a count");
    let ids: Vec<Uuid> = (0..held)
        .map(|_| Uuid::parse_str(&new_id()).expect("an identifier"))
        .collect();
    let mut writer = common::connect_past_the_store(&test.database_connection()).await;
    sqlx::query(
        "INSERT INTO wiki_revision_seals \
         (id, wiki_id, block_id, version, content_sha256, sealed_by, sealed_at) \
         SELECT t.id, $2, $3, 1000 + t.n, repeat('c', 64), $4, now() \
         FROM unnest($1::uuid[]) WITH ORDINALITY AS t(id, n)",
    )
    .bind(&ids)
    .bind(Uuid::parse_str(&wiki_id).expect("the wiki"))
    .bind(Uuid::parse_str(&page_id).expect("the page"))
    .bind(Uuid::parse_str(&user_id).expect("the user"))
    .execute(&mut writer)
    .await
    .expect("the page holds as many seals as it may");
    let refused = test
        .create_wiki_revision_seal(&NewRevisionSeal {
            id: &new_id(),
            wiki_id: &wiki_id,
            block_id: &page_id,
            version: v1,
            content_sha256: &sha256_hex(b"body"),
            attachments: &[],
            sealed_by: &user_id,
            sealed_at: 1_765_000_000_000,
            note: "",
        })
        .await
        .expect("asked");
    assert_eq!(refused, CreateSealOutcome::LimitReached, "one past the cap");

    let reviewer = common::user(&test, "reviewer").await;
    let signed_seal = ids[250].to_string();
    test.add_wiki_revision_seal_signoff(&NewSealSignOff {
        id: &new_id(),
        seal_id: &signed_seal,
        reviewer_id: &reviewer,
        signed_at: 1_765_000_000_000,
        note: "",
    })
    .await
    .expect("signed");
    let mut listed = Vec::new();
    let mut before = None;
    loop {
        let page = test
            .list_wiki_revision_seals(&page_id, before, 100)
            .await
            .expect("a page of seals");
        assert!(page.len() <= 100, "at most a page: {}", page.len());
        let Some(last) = page.last() else {
            break;
        };
        before = Some(last.version);
        listed.extend(page);
    }
    let versions: Vec<i64> = listed.iter().map(|seal| seal.version).collect();
    let expected: Vec<i64> = (1001..=1000 + MAX_SEALS_PER_PAGE).rev().collect();
    assert_eq!(versions, expected, "every seal once, newest first");
    let signed: Vec<&str> = listed
        .iter()
        .filter(|seal| !seal.sign_offs.is_empty())
        .map(|seal| seal.id.as_str())
        .collect();
    assert_eq!(
        signed,
        [signed_seal.as_str()],
        "the counter-sign is on its seal"
    );
    test.teardown().await;
}

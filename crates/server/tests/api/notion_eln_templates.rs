//! End-to-end HTTP, PostgreSQL and S3 tests of the bundle importer, wiki revision seals
//! and starter templates:
//! 1. Bounded streaming Notion/Obsidian `.zip` importer with `StreamingBlobSink` (R2 10 MiB
//!    equal non-trailing part invariant + blob deduplication + `[[WikiLink]]` + CSV).
//! 2. Wiki revision unified line-by-line Markdown diff & non-destructive restore.
//! 3. Immutable `SHA-256` ELN revision sealing (`can_seal_revisions` gate, downgrade audit
//!    read/verify preservation, PI counter-sign separation, HTML receipt download, and a
//!    later version of an attachment leaving the seal verified).
//! 4. 1-click atomic `EDU`, `IRB` (form made off, `board_form_consents` + `409
//!    consent_changed` + personal-space refusal), and `TEAM` starter templates.

use std::io::{Cursor, Write as _};

use fvoci_model::{BLOB_PART_BYTES, OrgKind, UserWorkspace};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::fake_s3::FakeS3;
use crate::files::{upload, uploaded_id};
use crate::oidc::org_of;
use crate::plans::{check_plan_limit, grant, on, operator};
use crate::wiki_isolation::{put_on, wiki_of};

const MIB: usize = 1024 * 1024;

fn build_stored_and_deflated_zip(entries: &[(&str, &[u8], zip::CompressionMethod)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, method) in entries {
        let opts = SimpleFileOptions::default().compression_method(*method);
        writer.start_file(*name, opts).expect("start zip entry");
        writer.write_all(data).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn doc_paragraphs(lines: &[&str]) -> Value {
    let content: Vec<Value> = lines
        .iter()
        .map(|line| json!({"type": "paragraph", "content": [{"type": "text", "text": line}]}))
        .collect();
    json!({"type": "doc", "content": content})
}

async fn make_wiki_page_with_revisions(client: &Client, wiki_id: &str) -> (String, i64, i64) {
    let page: Value = client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages"),
            &json!({"title": "Protocol 7"}),
        )
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("page id").to_owned();
    let at = format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}");
    let read0 = client.get(&at).await.value();
    client
        .patch(
            &at,
            &json!({
                "readAt": read0["updatedAt"],
                "body": doc_paragraphs(&["Step 1: Calibrate", "Step 2: Measure"])
            }),
        )
        .await
        .check_ok();
    let read1 = client.get(&at).await.value();
    client
        .patch(
            &at,
            &json!({
                "readAt": read1["updatedAt"],
                "body": doc_paragraphs(&["Step 1: Calibrate", "Step 2: Measure at 25C", "Step 3: Record"])
            }),
        )
        .await
        .check_ok();
    let versions: Vec<Value> = client.get(&format!("{at}/body-versions")).await.ok_json();
    let newest = versions[0]["version"].as_i64().expect("newest version");
    let oldest = versions.last().expect("at least two versions")["version"]
        .as_i64()
        .expect("oldest version");
    (page_id, oldest, newest)
}

fn build_notion_obsidian_zip() -> Vec<u8> {
    let mut payload = vec![0_u8; 10 * MIB + 512 * 1024];
    for (idx, byte) in payload.iter_mut().enumerate() {
        *byte = u8::try_from((idx.wrapping_mul(29) + (idx >> 10)) % 251).expect("byte");
    }
    let root_md = b"# Research Index\nSee [[Experiment Alpha|Alpha Run]] and [Direct](Experiment%20Alpha%2022222222222222222222222222222222.md).\n![[big_capture.bin]]\n![[big_capture_copy.bin]]\n";
    let child_md = b"# Experiment Alpha\nObservations verified.\n";
    let csv = "Name,완료,날짜,연락처\n세미나 1,예,2026년 5월 1일,pi@univ.ac.kr\n".as_bytes();
    build_stored_and_deflated_zip(&[
        (
            "Research Index 11111111111111111111111111111111.md",
            root_md,
            zip::CompressionMethod::Deflated,
        ),
        (
            "Research Index/Experiment Alpha 22222222222222222222222222222222.md",
            child_md,
            zip::CompressionMethod::Deflated,
        ),
        (
            "Seminars 33333333333333333333333333333333.csv",
            csv,
            zip::CompressionMethod::Deflated,
        ),
        (
            "Research Index/big_capture.bin",
            &payload,
            zip::CompressionMethod::Stored,
        ),
        (
            "Research Index/big_capture_copy.bin",
            &payload,
            zip::CompressionMethod::Stored,
        ),
    ])
}

#[tokio::test]
async fn notion_streaming_importer_r2_10mib_multipart_obsidian_wikilinks_and_dedup() {
    let s3 = FakeS3::start().await;
    let ts = Setup::native()
        .s3(s3.config())
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let archive = build_notion_obsidian_zip();

    let upload_id =
        crate::uploads::tus_upload_import(&ts.client, TEST_WORKSPACE_ID, "notion.zip", &archive)
            .await
            .expect("tus import upload");
    let imported: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/archive/import"),
            &json!({"uploadId": upload_id, "format": "notion"}),
        )
        .await
        .ok_json();
    assert_eq!(imported["imported"]["wikis"], json!(1), "{imported}");
    assert_eq!(imported["imported"]["boards"], json!(1), "{imported}");
    assert!(
        imported["imported"]["pages"].as_u64().unwrap_or(0) >= 2,
        "wiki hierarchy imported: {imported}"
    );
    assert_eq!(imported["imported"]["files"], json!(2), "{imported}");

    let counts = s3.counts();
    assert_eq!(
        counts.multipart_completes, 2,
        "both 10.5 MiB entries streamed via R2 multipart: {counts:?}"
    );
    assert_eq!(
        counts.deletes, 1,
        "duplicate staging blob deleted immediately upon SHA-256 dedup: {counts:?}"
    );
    let blob_rows = ts
        .app
        .store()
        .system()
        .texts_unchecked(&format!(
            "SELECT DISTINCT f.path || '|' || b.ref_count::text || '|' || b.size::text \
             FROM blobs AS b JOIN files AS f ON f.org_id = b.org_id AND f.blob_id = b.blob_id \
             WHERE b.org_id = '{org_id}'"
        ))
        .await
        .expect("query blobs");
    assert_eq!(
        blob_rows.len(),
        1,
        "two identical 10.5 MiB attachments deduplicate into 1 blobs row: {blob_rows:?}"
    );
    let mut parts_iter = blob_rows[0].split('|');
    let blob_key = parts_iter.next().expect("blob storage path");
    assert_eq!(parts_iter.next(), Some("2"), "ref_count == 2");
    assert_eq!(
        parts_iter.next(),
        Some((10 * MIB + 512 * 1024).to_string().as_str()),
        "exact blob size"
    );
    let part_sizes = s3
        .recorded_part_sizes(blob_key)
        .expect("recorded part sizes for deduplicated 10.5 MiB blob");
    assert_eq!(
        part_sizes,
        vec![BLOB_PART_BYTES, 512 * 1024],
        "R2 strict 10 MiB equal non-trailing part invariant"
    );
    assert_eq!(
        s3.open_multipart_count(),
        0,
        "no dangling S3 multipart uploads"
    );
}

#[tokio::test]
async fn wiki_revision_line_diff_and_non_destructive_restore() {
    let ts = Setup::native().start().await.init_basic().await;
    let (wiki_id, _) = wiki_of(&ts.client, "open").await;
    let (page_id, v1, v2) = make_wiki_page_with_revisions(&ts.client, &wiki_id).await;
    let base = format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}/body-versions");

    let diff: Value = ts
        .client
        .get(&format!("{base}/{v1}/diff/{v2}"))
        .await
        .ok_json();
    assert_eq!(diff["fromVersion"], json!(v1), "{diff}");
    assert_eq!(diff["toVersion"], json!(v2), "{diff}");
    assert!(
        diff["addedLines"].as_u64().unwrap_or(0) >= 2,
        "expected added lines: {diff}"
    );
    assert!(
        diff["removedLines"].as_u64().unwrap_or(0) >= 1,
        "expected removed lines: {diff}"
    );
    let hunks = diff["hunks"].as_array().expect("hunks array");
    assert!(!hunks.is_empty(), "diff must contain unified hunks");

    let restored: Value = ts
        .client
        .post_empty(&format!("{base}/{v1}/restore"))
        .await
        .ok_json();
    assert_eq!(restored["id"], json!(page_id), "restored same page");

    let after: Vec<Value> = ts.client.get(&base).await.ok_json();
    assert!(
        after.len() >= 3,
        "restore creates a new revision without rewriting history: {after:?}"
    );
    assert_eq!(
        after[0]["cause"],
        json!("restored"),
        "latest cause restored"
    );
    assert!(
        after.iter().any(|v| v["version"] == json!(v1))
            && after.iter().any(|v| v["version"] == json!(v2)),
        "prior revisions v1 and v2 preserved"
    );
}

async fn setup_eln_seal_fixture() -> (TestServer, Client, Client, String, String, String, i64) {
    let ts = Setup::native()
        .configure(on)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = org_of(&ts).await;
    let pi = ts.add_user("pi_reviewer").await;
    let pi_me: Value = pi.get("/users/me").await.ok_json();
    let pi_id = pi_me["id"].as_str().expect("pi user id");
    let (wiki_id, _) = wiki_of(&ts.client, "open").await;
    put_on(&ts.client, &wiki_id, pi_id, "editor").await;
    let (page_id, v1, _) = make_wiki_page_with_revisions(&ts.client, &wiki_id).await;
    let op = operator(&ts, &ts.client).await;
    (ts, op, pi, org_id, wiki_id, page_id, v1)
}

#[tokio::test]
async fn eln_revision_seal_plan_gate_pi_signoff_receipt_and_downgrade_safety() {
    let (_ts, op, pi, org_id, wiki_id, page_id, v1) = setup_eln_seal_fixture().await;
    let seal_url = format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}/body-versions/{v1}/seal");
    let list_seals_url = format!("{TEST_WS}/wikis/{wiki_id}/pages/{page_id}/seals");

    // Free org lacks can_seal_revisions -> 403 plan_limit.
    check_plan_limit(
        &op.post(&seal_url, &json!({"note": "Free attempt"})).await,
        "can_seal_revisions",
    );

    // Grant EDU_PRO (can_seal_revisions = true).
    grant(&op, &org_id, &json!({"tier": "edu_pro", "reason": "ELN"}))
        .await
        .check_ok();

    let sealed: Value = op
        .post(&seal_url, &json!({"note": "실험 1차 봉인"}))
        .await
        .created_json();
    let digest = sealed["contentSha256"].as_str().expect("64-hex digest");
    assert_eq!(digest.len(), 64, "SHA-256 hex digest length");
    op.post(&seal_url, &json!({"note": "dup"}))
        .await
        .check_status(StatusCode::CONFLICT);

    // Author cannot counter-sign own seal; distinct PI succeeds once.
    op.post(&format!("{seal_url}/sign-off"), &json!({"note": "self"}))
        .await
        .check_forbidden();
    let signed: Value = pi
        .post(
            &format!("{seal_url}/sign-off"),
            &json!({"note": "점검자 확인 완료"}),
        )
        .await
        .created_json();
    assert_eq!(
        signed["signOffs"].as_array().expect("signOffs").len(),
        1,
        "{signed}"
    );
    pi.post(&format!("{seal_url}/sign-off"), &json!({"note": "again"}))
        .await
        .check_status(StatusCode::CONFLICT);

    // Deterministic verification and HTML receipt download (ko + RFC 6266/8187 header).
    let verified: Value = op.get(&format!("{seal_url}/verify")).await.ok_json();
    assert_eq!(verified["verified"], json!(true), "{verified}");
    assert_eq!(verified["computedSha256"], json!(digest), "{verified}");

    let receipt = Client::send(
        op.request(Method::GET, &format!("{seal_url}/receipt"))
            .header("Accept-Language", "ko"),
    )
    .await;
    receipt.check_ok();
    let disp = receipt.header("content-disposition");
    assert!(
        disp.starts_with("attachment;") && disp.contains("eln-seal-v"),
        "RFC 6266 attachment disposition: {disp}"
    );
    assert!(
        receipt.text().contains(digest) && receipt.text().contains("점검자 확인 완료"),
        "receipt renders canonical digest and PI counter-sign"
    );

    // Downgrade back to Free: new seals/sign-offs blocked, existing audit reads/verify remain intact.
    grant(
        &op,
        &org_id,
        &json!({"tier": "free", "reason": "downgrade"}),
    )
    .await
    .check_ok();
    check_plan_limit(
        &pi.post(&format!("{seal_url}/sign-off"), &json!({"note": "after"}))
            .await,
        "can_seal_revisions",
    );
    let listed: Vec<Value> = op.get(&list_seals_url).await.ok_json();
    assert_eq!(
        listed.len(),
        1,
        "existing seals remain readable after downgrade"
    );
    let after_verify: Value = op.get(&format!("{seal_url}/verify")).await.ok_json();
    assert_eq!(
        after_verify["verified"],
        json!(true),
        "still verified after downgrade"
    );
    op.get(&format!("{seal_url}/receipt")).await.check_ok();
}

/// A seal keeps the file version it hashed: a later version of the attachment, with
/// one version kept, neither prunes the sealed one nor breaks the seal's verification.
#[tokio::test]
async fn a_new_version_of_an_attachment_leaves_an_earlier_seal_verified() {
    let ts = Setup::native()
        .configure(|config| config.max_file_versions = 1)
        .start()
        .await
        .init_basic()
        .await;
    let (wiki_id, _) = wiki_of(&ts.client, "open").await;
    let stored = uploaded_id(&upload(&ts.client, &wiki_id, "run.csv", b"temp,25\n").await);
    let page: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages"),
            &json!({"title": "Run 1"}),
        )
        .await
        .created_json();
    let at = format!(
        "{TEST_WS}/wikis/{wiki_id}/pages/{}",
        page["id"].as_str().expect("id")
    );
    let read = ts.client.get(&at).await.value();
    let body = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Raw data"}]},
        {"type": "file", "attrs": {"fileId": stored}}]});
    ts.client
        .patch(&at, &json!({"readAt": read["updatedAt"], "body": body}))
        .await
        .check_ok();
    let versions: Vec<Value> = ts
        .client
        .get(&format!("{at}/body-versions"))
        .await
        .ok_json();
    let version = versions[0]["version"].as_i64().expect("a kept version");
    let seal_url = format!("{at}/body-versions/{version}/seal");
    let sealed: Value = ts.client.post(&seal_url, &json!({})).await.created_json();
    assert_eq!(
        (
            &sealed["attachments"][0]["name"],
            &sealed["attachments"][0]["fileVersion"]
        ),
        (&json!(stored), &json!(1)),
        "the seal names the file version it hashed: {sealed}"
    );

    let next = uploaded_id(&upload(&ts.client, &wiki_id, "next.csv", b"temp,26\n").await);
    let file_versions = format!("{TEST_WS}/containers/{wiki_id}/files/{stored}/versions");
    ts.client
        .post(&file_versions, &json!({"baseVersion": 1, "fileId": next}))
        .await
        .check_created();
    let kept: Vec<Value> = ts.client.get(&file_versions).await.ok_json();
    let numbers: Vec<&Value> = kept.iter().map(|kept| &kept["version"]).collect();
    assert_eq!(numbers, [&json!(2), &json!(1)], "the sealed version stays");

    let verified: Value = ts.client.get(&format!("{seal_url}/verify")).await.ok_json();
    assert_eq!(verified["verified"], json!(true), "{verified}");
    assert_eq!(verified["missingAttachments"], json!([]), "{verified}");
    ts.teardown().await;
}

async fn verify_irb_consent_and_conflict(ts: &TestServer, board_id: &str, form: &Value) {
    let token = form["token"].as_str().expect("form token");
    let form_id = form["id"].as_str().expect("form id");
    let public_url = format!("/forms/{token}");
    // Made off: its consent is boilerplate until the researcher turns it on.
    assert_eq!(form["enabled"], json!(false), "the IRB form starts off");
    ts.anonymous()
        .get(&public_url)
        .await
        .check_status(StatusCode::NOT_FOUND);
    ts.client
        .patch(
            &format!("{TEST_WS}/boards/{board_id}/forms/{form_id}"),
            &json!({"enabled": true}),
        )
        .await
        .check_ok();
    let public: Value = ts.anonymous().get(&public_url).await.ok_json();
    let digest = public["consentDigest"].as_str().expect("consentDigest");
    let fields = public["fields"].as_array().expect("form fields");
    let slot_prop = fields[0]["propertyId"].as_str().expect("slot prop");
    let slot_opt = fields[0]["options"][0]["id"].as_str().expect("slot opt");
    let adult_prop = fields[1]["propertyId"].as_str().expect("adult prop");

    let submission = json!({
        "title": "P-2026-009",
        "values": { (slot_prop): slot_opt, (adult_prop): "true" },
        "consentAccepted": true,
        "consentDigest": digest
    });
    ts.anonymous()
        .post(&format!("{public_url}/submit"), &submission)
        .await
        .check_ok();

    let cards: Vec<Value> = ts
        .client
        .get(&format!("{TEST_WS}/boards/{board_id}/cards"))
        .await
        .ok_json();
    let submitted_card = cards
        .iter()
        .find(|c| c["title"] == json!("P-2026-009"))
        .expect("submitted participant card");
    let card_id = submitted_card["id"].as_str().expect("card id");
    let consent: Value = ts
        .client
        .get(&format!(
            "{TEST_WS}/boards/{board_id}/cards/{card_id}/form-consent"
        ))
        .await
        .ok_json();
    assert_eq!(
        consent["consentDigest"],
        json!(digest),
        "immutable consent snapshot"
    );

    // Mutate consent wording -> stale digest MUST return 409 consent_changed.
    ts.client
        .patch(
            &format!("{TEST_WS}/boards/{board_id}/forms/{form_id}"),
            &json!({"consentText": "Updated IRB Protocol v2 consent terms."}),
        )
        .await
        .check_ok();
    let stale = ts
        .anonymous()
        .post(&format!("{public_url}/submit"), &submission)
        .await;
    stale.check_status(StatusCode::CONFLICT);
    assert_eq!(
        stale.error_reason(),
        "consent_changed",
        "409 consent_changed guard"
    );
}

#[tokio::test]
async fn starter_templates_edu_irb_consent_team_and_personal_space_refusal() {
    let ts = Setup::local_mode().start().await.init_basic().await;

    let edu: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/starter-templates"),
            &json!({"preset": "edu_lab_seminar", "visibility": "open"}),
        )
        .await
        .created_json();
    assert_eq!(edu["preset"], json!("edu_lab_seminar"), "{edu}");
    assert_eq!(
        edu["containers"].as_array().expect("containers").len(),
        2,
        "{edu}"
    );
    assert!(edu["form"].is_null(), "EDU has no intake form");

    let team: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/starter-templates"),
            &json!({"preset": "team_project"}),
        )
        .await
        .created_json();
    assert_eq!(
        team["containers"].as_array().expect("containers").len(),
        2,
        "{team}"
    );

    let irb: Value = ts
        .client
        .post(
            &format!("{TEST_WS}/starter-templates"),
            &json!({"preset": "irb_recruitment", "visibility": "open"}),
        )
        .await
        .created_json();
    let irb_containers = irb["containers"].as_array().expect("IRB containers");
    assert_eq!(irb_containers.len(), 2, "IRB board + wiki");
    let irb_board_id = irb_containers[0]["id"].as_str().expect("IRB board id");
    let form = &irb["form"];
    assert_eq!(form["consentRequired"], json!(true), "{form}");
    verify_irb_consent_and_conflict(&ts, irb_board_id, form).await;

    // Personal space MUST refuse irb_recruitment (403) while permitting edu_lab_seminar.
    let workspaces: Vec<UserWorkspace> = ts.client.get("/users/me/workspaces").await.ok_json();
    let personal_ws = workspaces
        .iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace");
    ts.client
        .post(
            &format!("/w/{}/starter-templates", personal_ws.id),
            &json!({"preset": "irb_recruitment"}),
        )
        .await
        .check_forbidden();
    ts.client
        .post(
            &format!("/w/{}/starter-templates", personal_ws.id),
            &json!({"preset": "edu_lab_seminar"}),
        )
        .await
        .check_created();
}

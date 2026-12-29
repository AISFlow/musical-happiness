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
use reqwest::Method;
use serde_json::{Value, json};
use zip::CompressionMethod::{Deflated, Stored};
use zip::write::SimpleFileOptions;

use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::fake_s3::FakeS3;
use crate::files::{upload, uploaded_id};
use crate::oidc::org_of;
use crate::plans::{on, operator};
use crate::steps::Steps;
use crate::uploads::tus_upload_import;
use crate::wiki_isolation::{put_on, wiki_of};

const MIB: usize = 1024 * 1024;

/// What a visitor sends to the form of the IRB board.
const SUBMISSION: &str = r#"{"title": "P-2026-009", "values": {"{slot}": "{option}", "{adult}": "true"},
    "consentAccepted": true, "consentDigest": "{digest}"}"#;

fn build_stored_and_deflated_zip(entries: &[(&str, &[u8], zip::CompressionMethod)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data, method) in entries {
        let opts = SimpleFileOptions::default().compression_method(*method);
        writer.start_file(*name, opts).expect("start zip entry");
        writer.write_all(data).expect("write zip entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

fn doc_paragraphs(lines: &[&str]) -> String {
    let paragraph =
        |line: &&str| json!({"type": "paragraph", "content": [{"type": "text", "text": line}]});
    let content: Vec<Value> = lines.iter().map(paragraph).collect();
    json!({"type": "doc", "content": content}).to_string()
}

/// Makes a page of the wiki `{wiki}` with the title: `{page}`, at `{at}`.
async fn make_page(steps: &mut Steps, title: &str) {
    steps.name("title", title);
    let made = r#"POST {ws}/wikis/{wiki}/pages {"title": "{title}"} => 201 | page=/id"#;
    steps.run(made).await;
    steps.name("at", steps.filled("{ws}/wikis/{wiki}/pages/{page}"));
}

/// A page of the wiki `{wiki}` whose body was written twice: its oldest version and
/// its newest.
async fn make_wiki_page_with_revisions(steps: &mut Steps) -> (i64, i64) {
    make_page(steps, "Protocol 7").await;
    let first = ["Step 1: Calibrate", "Step 2: Measure"];
    steps.name("first", doc_paragraphs(&first));
    let second = [
        "Step 1: Calibrate",
        "Step 2: Measure at 25C",
        "Step 3: Record",
    ];
    steps.name("second", doc_paragraphs(&second));
    let asked = r#"
GET {at} => 200 | read=/updatedAt
PATCH {at} {"readAt": {read}, "body": {first}} => 200
GET {at} => 200 | read=/updatedAt
PATCH {at} {"readAt": {read}, "body": {second}} => 200
GET {at}/body-versions => 200"#;
    let versions: Vec<Value> = steps.run(asked).await.json();
    let newest = versions[0]["version"].as_i64().expect("newest version");
    let oldest = versions.last().expect("at least two versions");
    (oldest["version"].as_i64().expect("oldest version"), newest)
}

fn build_notion_obsidian_zip() -> Vec<u8> {
    let mut payload = vec![0_u8; 10 * MIB + 512 * 1024];
    for (idx, byte) in payload.iter_mut().enumerate() {
        *byte = u8::try_from((idx.wrapping_mul(29) + (idx >> 10)) % 251).expect("byte");
    }
    let root_md = b"# Research Index\nSee [[Experiment Alpha|Alpha Run]] and [Direct](Experiment%20Alpha%2022222222222222222222222222222222.md).\n![[big_capture.bin]]\n![[big_capture_copy.bin]]\n";
    let child_md = b"# Experiment Alpha\nObservations verified.\n";
    let csv = "Name,완료,날짜,연락처\n세미나 1,예,2026년 5월 1일,pi@univ.ac.kr\n".as_bytes();
    let root = "Research Index 11111111111111111111111111111111.md";
    let child = "Research Index/Experiment Alpha 22222222222222222222222222222222.md";
    let seminars = "Seminars 33333333333333333333333333333333.csv";
    let capture = "Research Index/big_capture.bin";
    let copy = "Research Index/big_capture_copy.bin";
    build_stored_and_deflated_zip(&[
        (root, root_md, Deflated),
        (child, child_md, Deflated),
        (seminars, csv, Deflated),
        (capture, &payload, Stored),
        (copy, &payload, Stored),
    ])
}

#[tokio::test]
async fn notion_streaming_importer_r2_10mib_multipart_obsidian_wikilinks_and_dedup() {
    let s3 = FakeS3::start().await;
    let setup = Setup::native().s3(s3.config());
    let ts = setup.start().await.init_basic().await;
    let org_id = org_of(&ts).await;
    let archive = build_notion_obsidian_zip();

    let upload = tus_upload_import(&ts.client, TEST_WORKSPACE_ID, "notion.zip", &archive);
    let mut steps = Steps::of(&ts);
    steps.name("upload", upload.await.expect("tus import upload"));
    let asked = r#"
# The hierarchy of the wiki is imported.
POST {ws}/archive/import {"uploadId": "{upload}", "format": "notion"} => 200
    | /imported/wikis is 1 | /imported/boards is 1 | /imported/pages >= 2
    | /imported/files is 2"#;
    steps.run(asked).await;

    let counts = s3.counts();
    // Both 10.5 MiB entries streamed via R2 multipart.
    assert_eq!(counts.multipart_completes, 2, "multipart: {counts:?}");
    // The duplicate staging blob is deleted immediately upon SHA-256 dedup.
    assert_eq!(counts.deletes, 1, "deduplicated: {counts:?}");
    let blob_rows = format!(
        "SELECT DISTINCT f.path || '|' || b.ref_count::text || '|' || b.size::text \
         FROM blobs AS b JOIN files AS f ON f.org_id = b.org_id AND f.blob_id = b.blob_id \
         WHERE b.org_id = '{org_id}'"
    );
    let system = ts.app.store().system();
    let blob_rows = system.texts_unchecked(&blob_rows).await;
    let blob_rows = blob_rows.expect("query blobs");
    // Two identical 10.5 MiB attachments deduplicate into 1 blobs row.
    assert_eq!(blob_rows.len(), 1, "one blobs row: {blob_rows:?}");
    let mut parts_iter = blob_rows[0].split('|');
    let blob_key = parts_iter.next().expect("blob storage path");
    assert_eq!(parts_iter.next(), Some("2"), "ref_count == 2");
    let size = (10 * MIB + 512 * 1024).to_string();
    assert_eq!(parts_iter.next(), Some(size.as_str()), "exact blob size");
    let part_sizes = s3.recorded_part_sizes(blob_key);
    let part_sizes = part_sizes.expect("recorded part sizes for the deduplicated blob");
    // R2 strict 10 MiB equal non-trailing part invariant.
    let equal_parts = vec![BLOB_PART_BYTES, 512 * 1024];
    assert_eq!(part_sizes, equal_parts, "equal non-trailing parts");
    let open = s3.open_multipart_count();
    assert_eq!(open, 0, "no dangling S3 multipart uploads");
}

#[tokio::test]
async fn wiki_revision_line_diff_and_non_destructive_restore() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("wiki", wiki_of(&ts.client, "open").await.0);
    let (v1, v2) = make_wiki_page_with_revisions(&mut steps).await;
    steps.name("v1", v1.to_string());
    steps.name("v2", v2.to_string());

    let asked = "
GET {at}/body-versions/{v1}/diff/{v2} => 200 | /fromVersion is {v1} | /toVersion is {v2}
    | /addedLines >= 2 | /removedLines >= 1";
    let diff = steps.run(asked).await.value();
    let hunks = diff["hunks"].as_array().expect("hunks array");
    assert!(!hunks.is_empty(), "diff must contain unified hunks");

    let asked = r#"
# The same page is restored, and the prior revisions v1 and v2 are preserved.
POST {at}/body-versions/{v1}/restore => 200 | /id is "{page}"
GET {at}/body-versions => 200 | /0/cause is "restored" | some {"version": {v1}}
    | some {"version": {v2}}"#;
    let after: Vec<Value> = steps.run(asked).await.json();
    // A restore creates a new revision without rewriting history.
    assert!(after.len() >= 3, "a new revision: {after:?}");
}

/// A server with plans, and its steps: `op` is the first user as an operator, `pi` an
/// editor of the wiki `{wiki}`, whose page has the seal of its oldest version at `{seal}`;
/// `{org}` is the organization.
async fn setup_eln_seal_fixture() -> (TestServer, Steps) {
    let setup = Setup::native().configure(on);
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("org", org_of(&ts).await);
    let pi = ts.add_user("pi_reviewer").await;
    let pi_me: Value = pi.get("/users/me").await.ok_json();
    let pi_id = pi_me["id"].as_str().expect("pi user id");
    let (wiki_id, _) = wiki_of(&ts.client, "open").await;
    put_on(&ts.client, &wiki_id, pi_id, "editor").await;
    steps.name("wiki", wiki_id);
    let (v1, _) = make_wiki_page_with_revisions(&mut steps).await;
    let op = operator(&ts, &ts.client).await;
    steps.person("op", &op).person("pi", &pi);
    let seal = format!("{}/body-versions/{v1}/seal", steps.named("at"));
    steps.name("seal", seal);
    (ts, steps)
}

#[tokio::test]
async fn eln_revision_seal_plan_gate_pi_signoff_receipt_and_downgrade_safety() {
    let (_ts, mut steps) = setup_eln_seal_fixture().await;
    let limit = r#"{"reason": "plan_limit", "capability": "can_seal_revisions"}"#;
    steps.name("limit", limit);

    let asked = r#"
# Free org lacks can_seal_revisions -> 403 plan_limit.
op: POST {seal} {"note": "Free attempt"} => 403 | has {limit}
# Grant EDU_PRO (can_seal_revisions = true).
op: PUT /operator/orgs/{org}/entitlements {"tier": "edu_pro", "reason": "ELN"} => 200
op: POST {seal} {"note": "실험 1차 봉인"} => 201 | digest=/contentSha256
op: POST {seal} {"note": "dup"} => 409
# Author cannot counter-sign own seal; distinct PI succeeds once.
op: POST {seal}/sign-off {"note": "self"} => 403
pi: POST {seal}/sign-off {"note": "점검자 확인 완료"} => 201 | /signOffs len 1
pi: POST {seal}/sign-off {"note": "again"} => 409
# Deterministic verification.
op: GET {seal}/verify => 200 | /verified is true | /computedSha256 is "{digest}""#;
    steps.run(asked).await;
    let digest = steps.named("digest").to_owned();
    assert_eq!(digest.len(), 64, "SHA-256 hex digest length");

    // HTML receipt download (ko + RFC 6266/8187 header).
    let receipt = steps.filled("{seal}/receipt");
    let receipt = steps.client("op").request(Method::GET, &receipt);
    let receipt = Client::send(receipt.header("Accept-Language", "ko")).await;
    receipt.check_ok();
    let disp = receipt.header("content-disposition");
    let attached = disp.starts_with("attachment;") && disp.contains("eln-seal-v");
    assert!(attached, "RFC 6266 attachment disposition: {disp}");
    // The receipt renders the canonical digest and the PI's counter-sign.
    let text = receipt.text();
    let renders = text.contains(&digest) && text.contains("점검자 확인 완료");
    assert!(renders, "receipt renders the digest and the counter-sign");

    let asked = r#"
# Downgrade back to Free: new seals/sign-offs blocked, existing audit reads/verify remain intact.
op: PUT /operator/orgs/{org}/entitlements {"tier": "free", "reason": "downgrade"} => 200
pi: POST {seal}/sign-off {"note": "after"} => 403 | has {limit}
# Existing seals remain readable after the downgrade, and still verified.
op: GET {at}/seals => 200 | len 1
op: GET {seal}/verify => 200 | /verified is true
op: GET {seal}/receipt => 200"#;
    steps.run(asked).await;
}

/// A seal keeps the file version it hashed: a later version of the attachment, with
/// one version kept, neither prunes the sealed one nor breaks the seal's verification.
#[tokio::test]
async fn a_new_version_of_an_attachment_leaves_an_earlier_seal_verified() {
    let setup = Setup::native().configure(|config| config.max_file_versions = 1);
    let ts = setup.start().await.init_basic().await;
    let (wiki_id, _) = wiki_of(&ts.client, "open").await;
    let stored = uploaded_id(&upload(&ts.client, &wiki_id, "run.csv", b"temp,25\n").await);
    let mut steps = Steps::of(&ts);
    steps.name("wiki", &wiki_id);
    steps.name("stored", stored);
    make_page(&mut steps, "Run 1").await;
    let asked = r#"
GET {at} => 200 | read=/updatedAt
PATCH {at} {"readAt": {read}, "body": {"type": "doc", "content": [
    {"type": "paragraph", "content": [{"type": "text", "text": "Raw data"}]},
    {"type": "file", "attrs": {"fileId": "{stored}"}}]}} => 200
GET {at}/body-versions => 200 | version=/0/version
# The seal names the file version it hashed.
POST {at}/body-versions/{version}/seal {} => 201 | /attachments/0/name is "{stored}"
    | /attachments/0/fileVersion is 1"#;
    steps.run(asked).await;

    let next = upload(&ts.client, &wiki_id, "next.csv", b"temp,26\n").await;
    steps.name("next", uploaded_id(&next));
    let asked = r#"
POST {ws}/containers/{wiki}/files/{stored}/versions {"baseVersion": 1, "fileId": "{next}"} => 201
# The sealed version stays.
GET {ws}/containers/{wiki}/files/{stored}/versions => 200 | /*/version is [2, 1]
GET {at}/body-versions/{version}/seal/verify => 200 | /verified is true
    | /missingAttachments is []"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// The form of the IRB board `{board}`, `{form}`, is at `/forms/{token}`.
async fn verify_irb_consent_and_conflict(steps: &mut Steps) {
    let asked = r#"
# Made off: its consent is boilerplate until the researcher turns it on.
nobody: GET /forms/{token} => 404
PATCH {ws}/boards/{board}/forms/{form} {"enabled": true} => 200
nobody: GET /forms/{token} => 200 | digest=/consentDigest | slot=/fields/0/propertyId
    | option=/fields/0/options/0/id | adult=/fields/1/propertyId"#;
    steps.run(asked).await;
    steps.name("sent", steps.filled(SUBMISSION));
    let asked = "
nobody: POST /forms/{token}/submit {sent} => 200
GET {ws}/boards/{board}/cards => 200";
    let cards: Vec<Value> = steps.run(asked).await.json();
    let submitted = cards.iter().find(|c| c["title"] == json!("P-2026-009"));
    let submitted = submitted.expect("submitted participant card");
    steps.name("card", submitted["id"].as_str().expect("card id"));
    let asked = r#"
# An immutable consent snapshot.
GET {ws}/boards/{board}/cards/{card}/form-consent => 200 | /consentDigest is "{digest}"
# Mutate consent wording -> stale digest MUST return 409 consent_changed.
PATCH {ws}/boards/{board}/forms/{form}
    {"consentText": "Updated IRB Protocol v2 consent terms."} => 200
nobody: POST /forms/{token}/submit {sent} => 409 | because consent_changed"#;
    steps.run(asked).await;
}

#[tokio::test]
async fn starter_templates_edu_irb_consent_team_and_personal_space_refusal() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);

    let asked = r#"
# EDU has no intake form.
POST {ws}/starter-templates {"preset": "edu_lab_seminar", "visibility": "open"} => 201
    | /preset is "edu_lab_seminar" | /containers len 2 | /form is null
POST {ws}/starter-templates {"preset": "team_project"} => 201 | /containers len 2
# IRB board + wiki; the IRB form starts off.
POST {ws}/starter-templates {"preset": "irb_recruitment", "visibility": "open"} => 201
    | /containers len 2 | board=/containers/0/id | /form/consentRequired is true
    | token=/form/token | form=/form/id | /form/enabled is false"#;
    steps.run(asked).await;
    verify_irb_consent_and_conflict(&mut steps).await;

    // Personal space MUST refuse irb_recruitment (403) while permitting edu_lab_seminar.
    let workspaces = steps.run("GET /users/me/workspaces => 200").await;
    let workspaces: Vec<UserWorkspace> = workspaces.json();
    let personal_ws = workspaces.iter().find(|w| w.kind == OrgKind::Personal);
    steps.name("own", &personal_ws.expect("personal workspace").id);
    let asked = r#"
POST /w/{own}/starter-templates {"preset": "irb_recruitment"} => 403
POST /w/{own}/starter-templates {"preset": "edu_lab_seminar"} => 201"#;
    steps.run(asked).await;
}

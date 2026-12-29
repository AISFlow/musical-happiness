//! Who has a file open in the editor: one lease of a file at a time, held by an editor
//! of its board and told to its readers, with the holder named only to whom presence
//! names them; a lease keeps nobody from writing a version. Its term is counted in the
//! server's unit tests (`app::file_leases`).

use std::io::{Cursor, Write as _};

use fvoci_model::ContainerVisibility::Private;
use fvoci_model::{Container, ContainerMember, ContainerRole};
use fvoci_server::file_text::fixtures::{build_simple_docx, build_simple_hwp, build_simple_hwpx};
use reqwest::StatusCode;
use serde_json::{Value, json};
use zip::CompressionMethod::Stored;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::common::{ApiResponse, Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{upload, uploaded_id};
use crate::oidc::org_of;
use crate::plans::{on, operator};
use crate::steps::Steps;

/// The signatures of the end of a ZIP's central directory, and of an entry of it.
const EOCD: [u8; 4] = [0x50, 0x4B, 0x05, 0x06];
const CENTRAL: [u8; 4] = [0x50, 0x4B, 0x01, 0x02];

/// What a plan without the studio refuses of the file `{file}`, once its lease was
/// refused: a version after its first, and its first version again.
const REFUSED_VERSIONS: &str = r#"
POST {files}/{file}/versions {"baseVersion": 1, "fileId": "{v2}"} => 403 | has {limit}
POST {files}/{file}/versions/1/restore {"baseVersion": 1} => 403 | has {limit}"#;

fn lease_path(board_id: &str, file_id: &str) -> String {
    format!("{TEST_WS}/containers/{board_id}/files/{file_id}/lease")
}

/// Asks for the lease of the file, or to hold on to the lease `lease_id`.
async fn asked(client: &Client, board_id: &str, file_id: &str, lease_id: &str) -> ApiResponse {
    let lease = json!({"leaseId": lease_id});
    client.put(&lease_path(board_id, file_id), &lease).await
}

async fn hold(client: &Client, board_id: &str, file_id: &str, lease_id: &str) -> Value {
    asked(client, board_id, file_id, lease_id).await.ok_json()
}

async fn refused(client: &Client, board_id: &str, file_id: &str, lease_id: &str) {
    let answer = asked(client, board_id, file_id, lease_id).await;
    assert_eq!(answer.status, StatusCode::CONFLICT, "{answer:?}");
    let problem: Value = answer.json();
    // A lease refused for being held says so.
    assert_eq!(problem["reason"], "file_being_edited", "the reason");
}

async fn told(client: &Client, board_id: &str, file_id: &str) -> (bool, String) {
    let lease: Value = client.get(&lease_path(board_id, file_id)).await.ok_json();
    let editor = lease["editorId"].as_str().expect("a string").to_owned();
    (lease["editing"].as_bool().expect("a flag"), editor)
}

/// Checks whom `client` is told to edit the file: nobody, where `editor` is empty.
async fn check_told(client: &Client, board_id: &str, file_id: &str, editor: &str) {
    let told = told(client, board_id, file_id).await;
    let edited = (!editor.is_empty(), editor.to_owned());
    assert_eq!(told, edited, "who edits the file");
}

async fn release(client: &Client, board_id: &str, file_id: &str, lease_id: &str) {
    let lease = format!("{}/{lease_id}", lease_path(board_id, file_id));
    client.delete(&lease).await.check_no_content();
}

fn lease_id(held: &Value) -> String {
    held["leaseId"].as_str().expect("a lease").to_owned()
}

/// Asks to make the uploaded file the version of `file` after its first.
async fn add_version(client: &Client, board_id: &str, file: &str, uploaded: &str) -> ApiResponse {
    let versions = format!("{TEST_WS}/containers/{board_id}/files/{file}/versions");
    let next = json!({"baseVersion": 1, "fileId": uploaded});
    client.post(&versions, &next).await
}

/// One editor holds a file's lease at a time, the same person's other window included;
/// the others are told who; holding on keeps it, letting it go frees the file for the
/// next; and a lease keeps nobody from writing a version.
#[tokio::test]
async fn one_editor_holds_a_file_s_lease_at_a_time() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    let other_file = uploaded_id(&upload(&ts.client, &board.id, "b.hwpx", b"other").await);
    let (owner, editor) = (ts.client.me().await.id, ts.client2.me().await.id);
    let member = ContainerMember::new(&board.id, &editor, ContainerRole::Editor);
    ts.client.add_member(&member).await.check_ok();

    check_told(&ts.client2, &board.id, &file_id, "").await;
    let held = hold(&ts.client, &board.id, &file_id, "").await;
    assert_eq!(held["seconds"], 90);
    let lease = lease_id(&held);

    refused(&ts.client2, &board.id, &file_id, "").await;
    refused(&ts.client, &board.id, &file_id, "").await;
    // Naming the holder's lease is no way in for another.
    refused(&ts.client2, &board.id, &file_id, &lease).await;
    check_told(&ts.client2, &board.id, &file_id, &owner).await;
    check_told(&ts.client, &board.id, &file_id, &owner).await;
    // Another file of the board is another lease.
    let theirs = lease_id(&hold(&ts.client2, &board.id, &other_file, "").await);

    let again = hold(&ts.client, &board.id, &file_id, &lease).await;
    assert_eq!(lease_id(&again), lease, "held on to, it is the same lease");

    // The editor writes a version while the lease is the owner's.
    let next = uploaded_id(&upload(&ts.client2, &board.id, "next.hwpx", b"second").await);
    let written = add_version(&ts.client2, &board.id, &file_id, &next).await;
    written.check_created();

    // Letting another's lease go is answered and changes nothing.
    release(&ts.client2, &board.id, &file_id, &lease).await;
    check_told(&ts.client2, &board.id, &file_id, &owner).await;
    release(&ts.client, &board.id, &file_id, &lease).await;
    check_told(&ts.client2, &board.id, &file_id, "").await;
    let taken = lease_id(&hold(&ts.client2, &board.id, &file_id, "").await);
    assert_ne!(taken, lease);
    check_told(&ts.client, &board.id, &file_id, &editor).await;
    // A lease let go of is no more its holder's to hold on to.
    refused(&ts.client, &board.id, &file_id, &lease).await;
    release(&ts.client2, &board.id, &file_id, &theirs).await;
    ts.teardown().await;
}

/// Readers of the board are told whether somebody edits a file and hold no lease; who
/// is not on the board, and who reads it by its link, are told nothing; a file the
/// board does not have is 404.
#[tokio::test]
async fn the_lease_is_held_by_editors_and_told_to_readers() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    let path = lease_path(&board.id, &file_id);
    let lease = lease_id(&hold(&ts.client, &board.id, &file_id, "").await);

    // Not on the board.
    let status = ts.client2.get(&path).await.status;
    let hidden = [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND].contains(&status);
    assert!(hidden, "{status}");
    let status = asked(&ts.client2, &board.id, &file_id, "").await.status;
    assert_ne!(status, StatusCode::OK);

    let viewer = ts.client2.me().await.id;
    let viewer = ContainerMember::new(&board.id, viewer, ContainerRole::Viewer);
    ts.client.add_member(&viewer).await.check_ok();
    assert!(told(&ts.client2, &board.id, &file_id).await.0);
    let held = asked(&ts.client2, &board.id, &file_id, "").await;
    held.check_forbidden();
    let let_go = format!("{path}/{lease}");
    ts.client2.delete(&let_go).await.check_forbidden();

    // By the link: nothing of the lease.
    let token = ts.share(&board.id).await;
    let anonymous = ts.anonymous();
    let shared = format!("/shared/{}/files/{file_id}/lease", board.id);
    let shared = format!("{shared}?readToken={token}");
    anonymous.get(&shared).await.check_not_found();
    let by_link = format!("{path}?readToken={token}");
    anonymous.get(&by_link).await.check_unauthorized();

    // A file of no such name, and one of another board.
    let elsewhere = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let theirs = uploaded_id(&upload(&ts.client, &elsewhere.id, "b.hwpx", b"b").await);
    for file in ["none.hwpx", theirs.as_str()] {
        let path = lease_path(&board.id, file);
        ts.client.get(&path).await.check_not_found();
        let held = asked(&ts.client, &board.id, file, "").await;
        held.check_not_found();
    }
    assert!(told(&ts.client, &board.id, &file_id).await.0, "still held");
    ts.teardown().await;
}

/// The holder is named as presence names people: a guest of the workspace sees who
/// shares a board role with them, a role through a team included, and so is told who
/// edits a file of a board they read. (Whoever holds a lease edits the board, and so
/// shares it with every reader of it that is no anonymous one: the empty `editorId` of
/// a holder the reader does not see stays the server's guard, not a case a test can
/// make.)
#[tokio::test]
async fn a_guest_on_the_board_is_told_who_edits_as_presence_names_them() {
    use crate::rooms::give_in;
    use crate::rooms_changes::workspace_admin;

    let ts = Setup::native().start().await.init_basic().await;
    workspace_admin(&ts).await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let file_id = uploaded_id(&upload(&ts.client, &board.id, "a.hwpx", b"first").await);
    let mut steps = Steps::of(&ts);
    steps.name("board", &board.id);
    // The holder edits through a team: no role of their own on the board.
    let team = r#"POST {ws}/teams {"name": "Writers"} => 200 | team=/id"#;
    steps.run(team).await;
    let holder = ts.client2.me().await.id;
    steps.name("holder", &holder);
    let asked = r#"
PUT {ws}/teams/{team}/members/{holder} {} => 204
PUT {ws}/containers/{board}/teams/{team} {"role": "editor"} => 204"#;
    steps.run(asked).await;
    let guest = ts
        .register_and_login("lease.guest", "lease.guest@sample.com", PASSWORD)
        .await;
    let guest_id = guest.me().await.id;
    give_in(&ts, TEST_WORKSPACE_ID, &board.id, &guest_id, "viewer").await;
    steps.name("guest", &guest_id);
    let demoted = r#"PUT {ws}/members/{guest} {"role": "guest"} => 200"#;
    steps.run(demoted).await;

    let lease = lease_id(&hold(&ts.client2, &board.id, &file_id, "").await);
    let role = fvoci_model::WorkspaceRole::Guest;
    let whom = std::slice::from_ref(&holder);
    let app = &ts.app;
    let seen = app.users_in_workspace(&guest_id, TEST_WORKSPACE_ID, role, whom);
    let seen = seen.await.expect("the users are read");
    assert_eq!(seen.len(), 1, "presence names the holder to the guest");
    check_told(&guest, &board.id, &file_id, &holder).await;
    // Whoever works in the workspace is told who.
    check_told(&ts.client, &board.id, &file_id, &holder).await;
    release(&ts.client2, &board.id, &file_id, &lease).await;
    ts.teardown().await;
}

/// A server with plans, a private board of its first user, `{board}`, whose files are
/// at `{files}`, and the steps of the server, in which `{org}` is its organization.
async fn planned() -> (TestServer, Steps, Container) {
    let setup = Setup::native().configure(on);
    let ts = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    steps.name("org", org_of(&ts).await);
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    steps.name("board", &board.id);
    steps.name("files", format!("{TEST_WS}/containers/{}/files", board.id));
    let limit = r#"{"reason": "plan_limit", "capability": "can_edit_hwp_studio"}"#;
    steps.name("limit", limit);
    (ts, steps, board)
}

/// The first user as an operator, `op` in the steps.
async fn operator_of(ts: &TestServer, steps: &mut Steps) -> Client {
    let op = operator(ts, &ts.client).await;
    steps.person("op", &op);
    op
}

/// Uploads a file to the board as `client`, and names it in the steps as the file is
/// named before its dot.
async fn sent(steps: &mut Steps, client: &Client, file: &str, bytes: &[u8]) {
    let uploaded = upload(client, steps.named("board"), file, bytes).await;
    let (name, _) = file.split_once('.').expect("a name and what kind it is");
    steps.name(name, uploaded_id(&uploaded));
}

async fn assert_hwp_edit_refused(steps: &mut Steps, file_id: &str, ext: &str) {
    steps.name("file", file_id);
    let lease = r#"PUT {files}/{file}/lease {"leaseId": ""} => 403 | has {limit}"#;
    steps.run(lease).await;
    let client = steps.client("").clone();
    sent(steps, &client, &format!("v2.{ext}"), b"v2").await;
    steps.run(REFUSED_VERSIONS).await;
}

/// Under `entitlements = on`, HWP/HWPX studio editing and version writes require
/// `can_edit_hwp_studio` (seeded false on `free`/`edu`, true on
/// `edu_pro`/`team`/`team_pro`/`enterprise`, overridable by operator), while read/download and
/// non-HWP files remain unrestricted.
#[tokio::test]
async fn hwp_studio_editing_is_gated_by_can_edit_hwp_studio_entitlement() {
    let (ts, mut steps, board) = planned().await;
    let hwpx = uploaded_id(&upload(&ts.client, &board.id, "회의록.hwpx", b"v1").await);
    let hwp = uploaded_id(&upload(&ts.client, &board.id, "안건.hwp", b"v1").await);
    sent(&mut steps, &ts.client, "notes.txt", b"v1").await;
    steps.name("hwpx", &hwpx);
    steps.name("hwp", &hwp);

    let asked = "
# FREE tier: GET /lease reports canEditHwpStudio: false, read/download works, edits are 403.
GET {files}/{hwpx}/lease => 200 | /canEditHwpStudio is false | /editing is false
GET {files}/{hwpx} => 200";
    steps.run(asked).await;
    assert_hwp_edit_refused(&mut steps, &hwpx, "hwpx").await;
    assert_hwp_edit_refused(&mut steps, &hwp, "hwp").await;

    // Non-HWP files remain editable on FREE.
    sent(&mut steps, &ts.client, "next.txt", b"v2").await;
    let saved = r#"POST {files}/{notes}/versions {"baseVersion": 1, "fileId": "{next}"} => 201"#;
    steps.run(saved).await;

    // Operator grants can_edit_hwp_studio override on FREE -> allowed immediately.
    let op = operator_of(&ts, &mut steps).await;
    let asked = r#"
op: PUT /operator/orgs/{org}/entitlements
    {"overrides": {"canEditHwpStudio": true}, "reason": "Enable HWP pilot"} => 200
op: GET {files}/{hwpx}/lease => 200 | /canEditHwpStudio is true
op: PUT {files}/{hwpx}/lease {"leaseId": ""} => 200 | held=/leaseId"#;
    steps.run(asked).await;
    sent(&mut steps, &op, "v2.hwpx", b"v2").await;
    let asked = r#"
op: POST {files}/{hwpx}/versions {"baseVersion": 1, "fileId": "{v2}"} => 201
op: DELETE {files}/{hwpx}/lease/{held} => 204
# EDU tier stays read-only (`can_edit_hwp_studio = false`); TEAM grants true.
op: PUT /operator/orgs/{org}/entitlements
    {"tier": "edu", "overrides": {}, "reason": "Move to EDU"} => 200
op: GET {files}/{hwpx}/lease => 200 | /canEditHwpStudio is false
op: PUT {files}/{hwpx}/lease {"leaseId": ""} => 403 | has {limit}
op: PUT /operator/orgs/{org}/entitlements
    {"tier": "team", "overrides": {}, "reason": "Upgrade to TEAM"} => 200
op: GET {files}/{hwpx}/lease => 200 | /canEditHwpStudio is true
op: PUT {files}/{hwp}/lease {"leaseId": ""} => 200 | held=/leaseId
op: DELETE {files}/{hwp}/lease/{held} => 204"#;
    steps.run(asked).await;
    ts.teardown().await;
}

/// With `entitlements = off`, FREE orgs have unrestricted HWP/HWPX studio editing.
#[tokio::test]
async fn hwp_studio_editing_is_unrestricted_when_entitlements_are_off() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;
    let hwpx = uploaded_id(&upload(&ts.client, &board.id, "자유.hwpx", b"v1").await);
    let lease: Value = ts.client.get(&lease_path(&board.id, &hwpx)).await.ok_json();
    assert_eq!(lease["canEditHwpStudio"], true);
    let held_id = lease_id(&hold(&ts.client, &board.id, &hwpx, "").await);
    release(&ts.client, &board.id, &hwpx, &held_id).await;
    ts.teardown().await;
}

/// Under `entitlements = on`, HWPX disguised as `.docx` and HWP disguised as `.bin` are
/// rejected by content sniffing with `403 plan_limit` on `FREE` across lease hold, version
/// save (both head and replacement upload), and version restore (both head and restored
/// version), while genuine `.docx` files stay editable.
#[tokio::test]
async fn renamed_hwp_and_hwpx_files_are_gated_by_content_bytes_on_free() {
    let (ts, mut steps, board) = planned().await;

    let zip_hwpx = build_simple_hwpx(&["회의록 본문"]);
    let ole_hwp = build_simple_hwp(&["안건 내용"]);
    let docx_v1 = build_simple_docx(&["Real Word v1"]);
    let docx_v2 = build_simple_docx(&["Real Word v2"]);

    let fake_docx = uploaded_id(&upload(&ts.client, &board.id, "disguised.docx", &zip_hwpx).await);
    let fake_bin = uploaded_id(&upload(&ts.client, &board.id, "legacy.bin", &ole_hwp).await);
    sent(&mut steps, &ts.client, "real.docx", &docx_v1).await;

    // 1. Disguised .docx (HWPX bytes) and .bin (HWP bytes) are refused on FREE.
    assert_hwp_edit_refused(&mut steps, &fake_docx, "docx").await;
    assert_hwp_edit_refused(&mut steps, &fake_bin, "bin").await;

    // 2. Real .docx stays editable on FREE: lease hold, version save, and restore all succeed.
    let asked = r#"
PUT {files}/{real}/lease {"leaseId": ""} => 200 | held=/leaseId
DELETE {files}/{real}/lease/{held} => 204"#;
    steps.run(asked).await;
    sent(&mut steps, &ts.client, "next.docx", &docx_v2).await;
    let asked = r#"
POST {files}/{real}/versions {"baseVersion": 1, "fileId": "{next}"} => 201
POST {files}/{real}/versions/1/restore {"baseVersion": 2} => 200"#;
    steps.run(asked).await;

    // 3. Replacement upload check: saving HWPX bytes onto a real .docx head is refused on FREE.
    sent(&mut steps, &ts.client, "smuggled.docx", &zip_hwpx).await;
    let asked = r#"POST {files}/{real}/versions {"baseVersion": 3, "fileId": "{smuggled}"} => 403
    | has {limit}"#;
    steps.run(asked).await;

    // 4. Restored version check: upgrade to TEAM, overwrite disguised.docx (v1 HWPX) with
    // real DOCX (v2), downgrade back to FREE -> restoring v1 HWPX must still be refused!
    let op = operator_of(&ts, &mut steps).await;
    steps.name("fake", &fake_docx);
    let to_team = r#"op: PUT /operator/orgs/{org}/entitlements
    {"tier": "team", "overrides": {}, "reason": "Allow version setup"} => 200"#;
    steps.run(to_team).await;
    sent(&mut steps, &op, "clean.docx", &docx_v2).await;
    let asked = r#"
op: POST {files}/{fake}/versions {"baseVersion": 1, "fileId": "{clean}"} => 201
op: PUT /operator/orgs/{org}/entitlements
    {"tier": "free", "overrides": {}, "reason": "Downgrade to FREE"} => 200
op: POST {files}/{fake}/versions/1/restore {"baseVersion": 2} => 403 | has {limit}"#;
    steps.run(asked).await;

    ts.teardown().await;
}

/// Prepends `prefix` to a ZIP archive and shifts EOCD `cd_offset` plus every central
/// directory `local_header_offset` by `+prefix.len()` (`zip -A` layout opened by web's
/// `zip-directory.ts`).
fn prefix_zip_adjusted(prefix: &[u8], zip_bytes: &[u8]) -> Vec<u8> {
    let read_u16 = |buf: &[u8], at: usize| u16::from_le_bytes([buf[at], buf[at + 1]]);
    let read_u32 = |buf: &[u8], at: usize| {
        u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
    };
    let shift = u32::try_from(prefix.len()).expect("prefix fits u32");
    let eocd_pos = zip_bytes.windows(4).rposition(|window| window == EOCD);
    let eocd_pos = eocd_pos.expect("zip has EOCD");
    let count = usize::from(read_u16(zip_bytes, eocd_pos + 10));
    let cd_offset = usize::try_from(read_u32(zip_bytes, eocd_pos + 16)).expect("cd fits usize");

    let mut out = Vec::with_capacity(prefix.len() + zip_bytes.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(zip_bytes);

    let cd = u32::try_from(cd_offset).expect("cd fits u32");
    let adj_cd = cd.checked_add(shift).expect("adjusted cd fits u32");
    let eocd_at = prefix.len() + eocd_pos;
    out[eocd_at + 16..eocd_at + 20].copy_from_slice(&adj_cd.to_le_bytes());

    let mut pos = prefix.len() + cd_offset;
    for _ in 0..count {
        let signature = &out[pos..pos + 4];
        assert_eq!(signature, CENTRAL, "a central directory entry at {pos}");
        let local_offset = read_u32(&out, pos + 42);
        let adj_local = local_offset.checked_add(shift).expect("adjusted local");
        out[pos + 42..pos + 46].copy_from_slice(&adj_local.to_le_bytes());
        let name_len = usize::from(read_u16(&out, pos + 28));
        let extra_len = usize::from(read_u16(&out, pos + 30));
        let comment_len = usize::from(read_u16(&out, pos + 32));
        pos += 46 + name_len + extra_len + comment_len;
    }
    out
}

/// Adds an entry to the archive, stored as it is.
fn store(writer: &mut ZipWriter<&mut Cursor<Vec<u8>>>, name: &str, bytes: &[u8]) {
    let stored = SimpleFileOptions::default().compression_method(Stored);
    writer.start_file(name, stored).expect("an entry starts");
    writer.write_all(bytes).expect("an entry is written");
}

fn build_stored_mimetype_only_hwpx(padding_bytes: usize) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    store(&mut writer, "mimetype", b"application/hwp+zip");
    if padding_bytes > 0 {
        store(&mut writer, "media/blob.bin", &vec![0xCD; padding_bytes]);
    }
    writer.finish().expect("zip finishes");
    cursor.into_inner()
}

fn build_large_docx(payload_bytes: usize, extra_parts: u32) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    let document =
        b"<w:document><w:body><w:p><w:r><w:t>Large Word</w:t></w:r></w:p></w:body></w:document>";
    store(&mut writer, "word/document.xml", document);
    let media = vec![0x42; payload_bytes];
    store(&mut writer, "word/media/large.bin", &media);
    for idx in 0..extra_parts {
        let name = format!("word/embeddings/very-long-embedded-part-name-number-{idx:04}.xml");
        store(&mut writer, &name, b"x");
    }
    writer.finish().expect("docx finishes");
    cursor.into_inner()
}

/// A 20-byte-prefixed HWPX ZIP (`zip -A` adjusted EOCD/CD offsets, matching web's
/// `zip-directory.ts`) renamed `.docx` must return `403 plan_limit` on `FREE` across lease
/// hold, version add (both head and replacement upload), and version restore — for both
/// manifest-bearing (`Contents/content.hpf`) and `mimetype`-only archives.
#[tokio::test]
async fn prefixed_hwpx_zip_named_docx_is_gated_on_free_across_hold_add_and_restore() {
    let (ts, mut steps, board) = planned().await;

    let prefix = b"01234567890123456789";
    let prefixed_manifest = prefix_zip_adjusted(prefix, &build_simple_hwpx(&["프리픽스 본문"]));
    let prefixed_mime_only =
        prefix_zip_adjusted(prefix, &build_stored_mimetype_only_hwpx(96 * 1024));
    assert_ne!(&prefixed_manifest[..4], &[0x50, 0x4B, 0x03, 0x04]);
    assert_ne!(&prefixed_mime_only[..4], &[0x50, 0x4B, 0x03, 0x04]);

    let docx_clean = build_simple_docx(&["Clean Word"]);
    let disguised_manifest =
        uploaded_id(&upload(&ts.client, &board.id, "prefixed.docx", &prefixed_manifest).await);
    let disguised_mime =
        uploaded_id(&upload(&ts.client, &board.id, "mimeonly.docx", &prefixed_mime_only).await);
    sent(&mut steps, &ts.client, "real.docx", &docx_clean).await;

    // 1. Direct hold, version add, and restore are refused with 403 plan_limit on FREE.
    assert_hwp_edit_refused(&mut steps, &disguised_manifest, "docx").await;
    assert_hwp_edit_refused(&mut steps, &disguised_mime, "docx").await;

    // 2. Replacement upload: smuggling prefixed HWPX onto a clean .docx is refused on FREE.
    sent(&mut steps, &ts.client, "smuggled.docx", &prefixed_mime_only).await;
    let asked = r#"POST {files}/{real}/versions {"baseVersion": 1, "fileId": "{smuggled}"} => 403
    | has {limit}"#;
    steps.run(asked).await;

    // 3. Restored older version: upgrade to TEAM, add clean .docx v2 over v1 prefixed HWPX,
    // downgrade to FREE -> restoring v1 prefixed HWPX is refused with 403 plan_limit.
    let op = operator_of(&ts, &mut steps).await;
    steps.name("fake", &disguised_manifest);
    let to_team = r#"op: PUT /operator/orgs/{org}/entitlements
    {"tier": "team", "overrides": {}, "reason": "Allow setup"} => 200"#;
    steps.run(to_team).await;
    sent(&mut steps, &op, "clean-v2.docx", &docx_clean).await;
    let asked = r#"
op: POST {files}/{fake}/versions {"baseVersion": 1, "fileId": "{clean-v2}"} => 201
op: PUT /operator/orgs/{org}/entitlements
    {"tier": "free", "overrides": {}, "reason": "Return to FREE"} => 200
op: POST {files}/{fake}/versions/1/restore {"baseVersion": 2} => 403 | has {limit}"#;
    steps.run(asked).await;

    ts.teardown().await;
}

/// Sniffing a large `.docx` on `FREE` reads only bounded tail + central directory byte
/// ranges (never opening the entire object with `range: None`) and caches the verdict so
/// repeated lease holds perform zero storage reads.
#[tokio::test]
async fn large_docx_sniff_uses_only_range_reads_and_caches_repeated_holds() {
    let setup = Setup::native().configure(on);
    let ts = setup.start().await.init_basic().await;
    let board = ts.create_board(TEST_WORKSPACE_ID, Private).await;

    let compact_docx = build_large_docx(1024 * 1024, 0);
    let wide_docx = build_large_docx(1024 * 1024, 900);
    let compact_id =
        uploaded_id(&upload(&ts.client, &board.id, "compact.docx", &compact_docx).await);
    let wide_id = uploaded_id(&upload(&ts.client, &board.id, "wide.docx", &wide_docx).await);

    let faults = ts.app.files().faults().expect("test-util backend");
    faults.record_opens();

    // 1. Compact CD (> 1 MiB file, CD fits inside 64 KiB tail): single bounded tail range read.
    let lease_compact = lease_id(&hold(&ts.client, &board.id, &compact_id, "").await);
    let opens = faults.take_opens();
    assert_eq!(opens.len(), 1, "expected 1 tail range read: {opens:?}");
    // It must use a bounded range read, never None.
    let range = opens[0].range.as_ref().expect("a bounded range read");
    let read = range.end - range.start;
    assert_eq!(read, 65_557, "only tail window read: {range:?}");

    // Repeated lease renewals + release + fresh hold hit the immutable-path cache: 0 reads!
    let renewed = lease_id(&hold(&ts.client, &board.id, &compact_id, &lease_compact).await);
    assert_eq!(renewed, lease_compact);
    release(&ts.client, &board.id, &compact_id, &lease_compact).await;
    let reheld = lease_id(&hold(&ts.client, &board.id, &compact_id, "").await);
    release(&ts.client, &board.id, &compact_id, &reheld).await;
    let opens = faults.take_opens();
    assert!(opens.is_empty(), "cached holds read no storage: {opens:?}");

    // 2. Wide CD (> 1 MiB file, > 64 KiB CD): exactly tail + central directory range reads.
    let lease_wide = lease_id(&hold(&ts.client, &board.id, &wide_id, "").await);
    let wide_opens = faults.take_opens();
    let reads = wide_opens.len();
    assert_eq!(reads, 2, "tail + CD range reads only: {wide_opens:?}");
    let mut total_bytes = 0_u64;
    for open in &wide_opens {
        // Bounded range reads, never the full object with None.
        let range = open.range.as_ref().expect("a bounded range read");
        total_bytes += range.end - range.start;
    }
    let wide_len = u64::try_from(wide_docx.len()).expect("len fits u64");
    // O(tail + CD) reads.
    let bounded = total_bytes < 200_000 && total_bytes < wide_len / 5;
    assert!(bounded, "{total_bytes} B of {wide_len} B ({wide_opens:?})");
    release(&ts.client, &board.id, &wide_id, &lease_wide).await;

    // Subsequent hold on the wide .docx is also cached: 0 storage reads!
    let reheld_wide = lease_id(&hold(&ts.client, &board.id, &wide_id, "").await);
    release(&ts.client, &board.id, &wide_id, &reheld_wide).await;
    let opens = faults.take_opens();
    assert!(opens.is_empty(), "cached wide-CD holds read no storage");

    ts.teardown().await;
}

//! File versions API tests: list/read/add/restore, retention pruning, trash/GC cleanup.
use std::fmt::Display;

use fvoci_model::{Block, BlockType, Container, ContainerVisibility, FileRecord, new_id};
use fvoci_server::app::ChangeNotification;
use fvoci_server::auth::now_millis;
use fvoci_server::auth::secret::new_secret;
use fvoci_server::file_text::fixtures::{
    DocPiece, DocProtection, DocTable, build_doc, build_hwp, build_simple_docx, build_simple_hwp,
    build_simple_hwpx, hwp_para_text,
};
use fvoci_store::{BlockFilter, Store, VersionAdded};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, PASSWORD, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::files::{attach, upload_in, uploaded_id};
use crate::loose_objects::{exists, remove_doomed};

/// A file of a container, as `client` reads it and writes its versions.
struct Versioned<'a> {
    client: &'a Client,
    workspace_id: String,
    board_id: String,
    id: String,
}

impl<'a> Versioned<'a> {
    /// A file of its own: an upload with these bytes.
    async fn upload(
        client: &'a Client,
        (workspace_id, board_id): (&str, &str),
        name: &str,
        data: &[u8],
    ) -> Self {
        let id = uploaded_id(&upload_in(client, workspace_id, board_id, name, data).await);
        Self {
            client,
            workspace_id: workspace_id.to_owned(),
            board_id: board_id.to_owned(),
            id,
        }
    }

    /// The same file as another client asks for it.
    fn by<'b>(&self, client: &'b Client) -> Versioned<'b> {
        Versioned {
            client,
            workspace_id: self.workspace_id.clone(),
            board_id: self.board_id.clone(),
            id: self.id.clone(),
        }
    }

    /// Another file of the same container.
    fn named(&self, id: &str) -> Self {
        Self {
            id: id.to_owned(),
            ..self.by(self.client)
        }
    }

    fn path(&self) -> String {
        let (workspace_id, board_id) = (&self.workspace_id, &self.board_id);
        format!("/w/{workspace_id}/containers/{board_id}/files/{}", self.id)
    }

    fn list_path(&self) -> String {
        format!("{}/versions", self.path())
    }

    fn version_path(&self, version: impl Display) -> String {
        format!("{}/versions/{version}", self.path())
    }

    fn diff_path(&self, from: impl Display, to: impl Display) -> String {
        format!("{}/versions/{from}/diff/{to}", self.path())
    }

    async fn list(&self) -> Vec<Value> {
        self.client.get(&self.list_path()).await.ok_json()
    }

    async fn said(&self) -> Vec<(i64, bool, Option<i64>)> {
        said(&self.list().await)
    }

    async fn bytes(&self) -> Vec<u8> {
        bytes_at(self.client, &self.path()).await
    }

    async fn bytes_of(&self, version: i64) -> Vec<u8> {
        bytes_at(self.client, &self.version_path(version)).await
    }

    async fn diff(&self, from: i64, to: i64) -> Value {
        self.client.get(&self.diff_path(from, to)).await.ok_json()
    }

    /// Uploads `data` to the container as a file of the same kind, and returns its
    /// identifier.
    async fn next(&self, data: &[u8]) -> String {
        let (_, extension) = self.id.split_once('.').expect("an extension");
        let place = (self.workspace_id.as_str(), self.board_id.as_str());
        let name = format!("next.{extension}");
        Self::upload(self.client, place, &name, data).await.id
    }

    /// Asks that an upload become the file's version, made from `base`.
    async fn write(&self, base: i64, upload_id: &str) -> ApiResponse {
        let version = json!({"baseVersion": base, "fileId": upload_id});
        self.client.post(&self.list_path(), &version).await
    }

    /// Uploads `data` and makes it the file's version after `base`.
    async fn add(&self, base: i64, data: &[u8]) {
        let upload_id = self.next(data).await;
        self.write(base, &upload_id).await.check_created();
    }

    async fn restore(&self, version: i64, base: i64) -> ApiResponse {
        let path = format!("{}/restore", self.version_path(version));
        self.client.post(&path, &json!({"baseVersion": base})).await
    }

    /// The places in the file storage of the versions kept of the file, the newest first.
    async fn places(&self, ts: &TestServer) -> Vec<String> {
        let versions = ts.app.store().file_versions(&self.board_id, &self.id).await;
        let versions = versions.expect("the versions are read").into_iter();
        versions.map(|version| version.path).collect()
    }

    /// The size the attachment of the file says, if it says one.
    async fn attached_size(&self, ts: &TestServer) -> Option<i64> {
        let attachments = BlockFilter {
            block_type: Some(BlockType::Attachment),
            ..BlockFilter::container(&self.board_id)
        };
        let blocks = ts.app.store().get_blocks(&attachments).await;
        let blocks = blocks.expect("the attachments are read");
        let mut blocks = blocks.iter();
        let block = blocks.find(|block| block.attachment_file() == Some(&self.id));
        block.expect("the file is attached").fields["size"].as_i64()
    }
}

/// What a list says of each version: its number, whether it is the newest, and the
/// version it went back to.
fn said(versions: &[Value]) -> Vec<(i64, bool, Option<i64>)> {
    let said = |version: &Value| {
        (
            version["version"].as_i64().expect("a number"),
            version["isCurrent"].as_bool().expect("a flag"),
            version["restoredFrom"].as_i64(),
        )
    };
    versions.iter().map(said).collect()
}

async fn bytes_at(client: &Client, path: &str) -> Vec<u8> {
    let response = client.get(path).await;
    response.check_ok();
    response.body
}

/// A file of a new board of the first user in the test workspace.
async fn file_on<'a>(
    ts: &'a TestServer,
    visibility: ContainerVisibility,
    name: &str,
    data: &[u8],
) -> Versioned<'a> {
    let board = ts.create_board(TEST_WORKSPACE_ID, visibility).await;
    Versioned::upload(&ts.client, (TEST_WORKSPACE_ID, &board.id), name, data).await
}

/// An open board of the first user with a file `a.txt` that says "first".
async fn board_with_file(ts: &TestServer) -> Versioned<'_> {
    file_on(ts, ContainerVisibility::Open, "a.txt", b"first").await
}

/// Collects the files made before `before` that nothing shows; how many.
async fn collect(ts: &TestServer, before: i64) -> usize {
    let collected = ts.app.store().collect_unreferenced_files(before).await;
    collected.expect("collected").len()
}

/// Which of these objects are in the file storage.
async fn stored(ts: &TestServer, places: &[String]) -> Vec<String> {
    let mut stored = Vec::new();
    for place in places {
        if exists(ts, place).await {
            stored.push(place.clone());
        }
    }
    stored
}

#[track_caller]
fn check_stale(answer: &ApiResponse) {
    answer.check_status(StatusCode::CONFLICT);
    let (reason, problem) = (answer.error_reason(), answer.problem_type());
    assert_eq!(reason, "file_version_stale", "the reason");
    assert_eq!(
        problem, "/problems/file-version-stale",
        "the problem's page"
    );
}

/// A file that was never written anew has one version, its upload, by who uploaded
/// it. A new version is what the file is read as from then on; the one before stays to
/// be read; and the upload that became the version is no file of its own.
#[tokio::test]
async fn a_new_version_is_what_the_file_is_and_the_one_before_stays() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    let (user1, user2) = (ts.client.me().await.id, ts.client2.me().await.id);
    let only = file.list().await;
    assert_eq!(said(&only), [(1, true, None)]);
    assert_eq!(only[0]["createdBy"], user1);
    assert_eq!(only[0]["size"], 5);
    assert_eq!(file.bytes_of(1).await, b"first");

    // The second user edits the open board once they joined it.
    let join = format!("{TEST_WS}/containers/{}/join", file.board_id);
    ts.client2.post(&join, &json!({})).await.check_ok();
    let uploaded = file.by(&ts.client2).next(b"the second").await;
    let added = file.by(&ts.client2).write(1, &uploaded).await;
    let made: Value = added.created_json();
    assert_eq!(said(std::slice::from_ref(&made)), [(2, true, None)]);
    assert_eq!(made["createdBy"], user2);
    assert_eq!(made["size"], 10);
    assert_eq!(file.bytes().await, b"the second");
    let info = ts.client.get(&format!("{}/info", file.path())).await;
    let info: Value = info.ok_json();
    assert_eq!(info["size"], 10);
    assert_eq!(info["name"], "a.txt", "the file keeps its name");
    let both = file.list().await;
    assert_eq!(said(&both), [(2, true, None), (1, false, None)]);
    assert_eq!(both[1]["createdBy"], user1);
    assert_eq!(file.bytes_of(1).await, b"first");
    assert_eq!(file.bytes_of(2).await, b"the second");

    let part = file.named(&uploaded);
    let info = format!("{}/info", part.path());
    for path in [part.path(), info, part.list_path()] {
        ts.client.get(&path).await.check_not_found();
    }
    for missing in ["3", "0", "-1", "one"] {
        let status = ts.client.get(&file.version_path(missing)).await.status;
        let refused = [StatusCode::NOT_FOUND, StatusCode::BAD_REQUEST];
        assert!(refused.contains(&status), "{missing}: {status}");
    }
    ts.teardown().await;
}

/// Going back to a version writes its bytes as a new version, by who went back, that
/// names the one gone back to; the versions between stay. Going back to the newest
/// changes nothing. A wiki's file has versions as a board's has.
#[tokio::test]
async fn going_back_to_a_version_writes_a_new_one() {
    let ts = Setup::native().start().await.init_basic().await;
    let private = json!({"visibility": "private"});
    let wiki = ts.client.post(&format!("{TEST_WS}/wikis"), &private).await;
    let wiki: Container = wiki.created_json();
    let place = (TEST_WORKSPACE_ID, wiki.id.as_str());
    let of_wiki = Versioned::upload(&ts.client, place, "a.txt", b"first").await;
    let outsiders = of_wiki.by(&ts.client2);
    for file in [board_with_file(&ts).await, of_wiki] {
        file.add(1, b"the second").await;
        let restored: Value = file.restore(1, 2).await.ok_json();
        assert_eq!(said(&[restored]), [(3, true, Some(1))]);
        assert_eq!(file.bytes().await, b"first");
        let all = [(3, true, Some(1)), (2, false, None), (1, false, None)];
        assert_eq!(file.said().await, all);
        let kept = file.places(&ts).await;
        assert_eq!(kept[0], kept[2], "a version gone back to shares its blob");

        let same: Value = file.restore(3, 3).await.ok_json();
        assert_eq!(same["version"], 3, "the newest is left as it is");
        assert_eq!(file.list().await.len(), 3);
        file.restore(9, 3).await.check_not_found();
        let nothing = file.named("nothing.txt");
        nothing.restore(1, 1).await.check_not_found();
    }
    let list = ts.client2.get(&outsiders.list_path()).await;
    list.check_not_found();
    ts.teardown().await;
}

/// A version is written from the version the request names. If the file has a newer
/// one, nothing changes: 409 with the reason, and the upload stays a file of the board.
#[tokio::test]
async fn a_version_written_from_an_older_one_is_a_conflict() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    file.add(1, b"the second").await;
    for base in [1, 3, 0] {
        let late = file.next(b"late").await;
        check_stale(&file.write(base, &late).await);
        let still = file.named(&late).bytes().await;
        assert_eq!(still, b"late", "the upload is still a file");
        check_stale(&file.restore(1, base).await);
    }
    assert_eq!(file.said().await, [(2, true, None), (1, false, None)]);
    assert_eq!(file.bytes().await, b"the second");
    ts.teardown().await;
}

/// Of two versions written at once from the same version, one is written and the
/// other is a conflict whose upload stays a file. Both files are up before: only the
/// two writes are made together.
#[tokio::test]
async fn of_two_versions_written_at_once_one_is_a_conflict() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    for round in 1..=5 {
        let one = file.next(b"one").await;
        let other = file.next(b"other").await;
        let (first, second) = tokio::join!(file.write(round, &one), file.write(round, &other));
        let (lost, lost_upload, won_bytes) = match (first.status, second.status) {
            (StatusCode::CREATED, StatusCode::CONFLICT) => (second, other, &b"one"[..]),
            (StatusCode::CONFLICT, StatusCode::CREATED) => (first, one, &b"other"[..]),
            statuses => panic!("round {round}: {statuses:?}"),
        };
        check_stale(&lost);
        assert_eq!(file.bytes().await, won_bytes);
        file.named(&lost_upload).bytes().await;
        let count = usize::try_from(round).expect("small") + 1;
        assert_eq!(file.list().await.len(), count);
    }
    ts.teardown().await;
}

/// A version gone back to and one written at once from the same version: one of the
/// two is the file's new version, the other a conflict, and no number is given twice.
#[tokio::test]
async fn of_a_version_gone_back_to_and_one_written_at_once_one_is_a_conflict() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    file.add(1, b"the second").await;
    for base in 2..=6 {
        let next = file.next(b"written").await;
        let (back, added) = tokio::join!(file.restore(1, base), file.write(base, &next));
        let (lost, won_bytes) = match (back.status, added.status) {
            (StatusCode::OK, StatusCode::CONFLICT) => (added, &b"first"[..]),
            (StatusCode::CONFLICT, StatusCode::CREATED) => (back, &b"written"[..]),
            statuses => panic!("from {base}: {statuses:?}"),
        };
        check_stale(&lost);
        assert_eq!(file.bytes().await, won_bytes);
        let said = file.said().await;
        let numbers: Vec<i64> = said.iter().map(|version| version.0).collect();
        let counted: Vec<i64> = (1..=base + 1).rev().collect();
        assert_eq!(numbers, counted, "from {base}");
    }
    ts.teardown().await;
}

/// The attachments that give a file say the size of its newest version: as they are
/// made, once one is written and once one is gone back to; the attachment of another
/// file is left.
#[tokio::test]
async fn an_attachment_says_the_size_of_the_newest_version() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    let other = file.named(&file.next(b"another").await);
    for file in [&file, &other] {
        attach(&ts.client, &file.board_id, &file.id).await;
    }
    let sizes = async || {
        (
            file.attached_size(&ts).await,
            other.attached_size(&ts).await,
        )
    };
    assert_eq!(sizes().await, (Some(5), Some(7)));
    file.add(1, b"the second").await;
    assert_eq!(sizes().await, (Some(10), Some(7)));
    file.restore(1, 2).await.check_ok();
    assert_eq!(sizes().await, (Some(5), Some(7)));
    ts.teardown().await;
}

/// The versions of a file a card attaches stay while the card is in the trash and
/// are there when it comes back; once the card is removed for good and the file is
/// collected, the versions and their objects are gone.
#[tokio::test]
async fn versions_go_for_good_with_the_card_that_attached_their_file() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    let card_id = attach(&ts.client, &file.board_id, &file.id).await;
    file.add(1, b"the second").await;
    file.restore(1, 2).await.check_ok();
    let kept = file.places(&ts).await;
    assert_eq!(kept.len(), 3, "{kept:?}");
    let me = ts.client.me().await.id;
    let to_the_trash = async || {
        let told = ChangeNotification::default();
        let deleted = ts.app.delete_block_unchecked(&card_id, &me, told).await;
        deleted.expect("the card goes to the trash");
    };

    to_the_trash().await;
    let collected = collect(&ts, i64::MAX).await;
    assert_eq!(collected, 0, "the card in the trash holds its file");
    assert_eq!(remove_doomed(&ts, now_millis()).await.removed, 0);
    let back = ts.app.undelete_block_unchecked(&card_id, &me).await;
    back.expect("the card comes back");
    assert_eq!(file.list().await.len(), 3);
    assert_eq!(file.bytes_of(2).await, b"the second");

    to_the_trash().await;
    let purged = ts.app.store().purge_trash(i64::MAX).await;
    purged.expect("the trash is purged");
    let collected = collect(&ts, i64::MAX).await;
    assert_eq!(collected, 1, "the file nothing shows any more");
    assert_eq!(remove_doomed(&ts, now_millis()).await.removed, 2);
    assert!(stored(&ts, &kept).await.is_empty(), "{kept:?} went");
    ts.client.get(&file.list_path()).await.check_not_found();
    ts.teardown().await;
}

/// What cannot become a version is refused at `/fileId`, and nothing changes: a file
/// the board does not have, the file itself, one of another kind, one a block shows,
/// one with versions of its own, and a file of another board.
#[tokio::test]
async fn an_upload_that_cannot_become_a_version_is_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    let place = (TEST_WORKSPACE_ID, file.board_id.as_str());
    let other_kind = Versioned::upload(&ts.client, place, "b.pdf", b"bytes").await;
    let shown = file.named(&file.next(b"bytes").await);
    attach(&ts.client, &file.board_id, &shown.id).await;
    let versioned = file.named(&file.next(b"bytes").await);
    versioned.add(1, b"again").await;
    // Of other bytes, so that its board is all that is wrong with it.
    let open = ContainerVisibility::Open;
    let elsewhere = file_on(&ts, open, "c.txt", b"elsewhere").await;
    for (what, upload_id) in [
        ("missing", "nothing.txt"),
        ("itself", &file.id),
        ("of another kind", &other_kind.id),
        ("shown", &shown.id),
        ("with versions", &versioned.id),
        ("of another board", &elsewhere.id),
    ] {
        let answer = file.write(1, upload_id).await;
        answer.check_bad_request();
        assert_eq!(answer.refused_at(), "/fileId", "{what}");
    }
    for body in [json!({"fileId": other_kind.id}), json!({"baseVersion": 1})] {
        let answer = ts.client.post(&file.list_path(), &body).await;
        answer.check_bad_request();
    }
    assert_eq!(file.said().await, [(1, true, None)]);
    for kept in [&other_kind, &shown, &versioned] {
        kept.bytes().await;
    }
    ts.teardown().await;
}

/// Who reads the board reads the versions and writes none; who is not on it gets
/// nothing; and nobody reads a version by the board's link: the routes of the board
/// take no read token, and the shared ones have none for versions.
#[tokio::test]
async fn versions_are_read_by_readers_and_written_by_editors() {
    // Public links are allowed, so that the link is one a reader holds.
    let ts = Setup::local_mode().start().await.init_basic().await;
    let file = file_on(&ts, ContainerVisibility::Private, "a.txt", b"first").await;
    file.add(1, b"the second").await;
    let spare = file.next(b"spare").await;
    let theirs = file.by(&ts.client2);
    let list = file.list_path();

    // Not on the board.
    for path in [&list, &file.version_path(1)] {
        let status = ts.client2.get(path).await.status;
        let refused = [StatusCode::FORBIDDEN, StatusCode::NOT_FOUND];
        assert!(refused.contains(&status), "{path}: {status}");
    }
    let written = theirs.write(2, &spare).await;
    assert_ne!(written.status, StatusCode::CREATED);

    let viewer = fvoci_model::ContainerMember {
        container_id: file.board_id.clone(),
        user_id: ts.client2.me().await.id,
        role: fvoci_model::ContainerRole::Viewer,
        synthetic: false,
        inherited_role: None,
    };
    ts.client.add_member(&viewer).await.check_ok();
    assert_eq!(theirs.list().await.len(), 2);
    assert_eq!(theirs.bytes_of(1).await, b"first");
    theirs.write(2, &spare).await.check_forbidden();
    theirs.restore(1, 2).await.check_forbidden();

    // By the link: the newest version, and no way to the ones before.
    let token = ts.share(&file.board_id).await;
    let anonymous = ts.anonymous();
    let shared = format!("/shared/{}/files/{}", file.board_id, file.id);
    let newest = bytes_at(&anonymous, &format!("{shared}?readToken={token}")).await;
    assert_eq!(newest, b"the second");
    for path in ["versions", "versions/1"] {
        let path = format!("{shared}/{path}?readToken={token}");
        anonymous.get(&path).await.check_not_found();
    }
    for path in [&list, &file.version_path(1)] {
        let path = format!("{path}?readToken={token}");
        anonymous.get(&path).await.check_unauthorized();
    }
    let said = file.said().await;
    assert_eq!(said, [(2, true, None), (1, false, None)], "nothing written");
    ts.teardown().await;
}

/// The server keeps the newest versions of a file, as many as it is set to: the
/// oldest goes as a new one comes, and its object with it.
#[tokio::test]
async fn the_oldest_version_goes_when_more_are_written_than_are_kept() {
    let setup = Setup::native().configure(|config| config.max_file_versions = 3);
    let ts = setup.start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    for base in 1..=2 {
        file.add(base, b"more").await;
    }
    let three = file.places(&ts).await;
    assert_eq!(three.len(), 3);
    file.add(3, b"the fourth").await;

    let kept = [(4, true, None), (3, false, None), (2, false, None)];
    assert_eq!(file.said().await, kept);
    ts.client.get(&file.version_path(1)).await.check_not_found();
    file.restore(1, 4).await.check_not_found();
    // The first is doomed, and there until removed.
    assert_eq!(stored(&ts, &three).await, three);
    assert_eq!(remove_doomed(&ts, now_millis()).await.removed, 1);
    assert_eq!(stored(&ts, &three).await, three[..2]);
    let kept = file.places(&ts).await;
    assert_eq!(stored(&ts, &kept).await, kept);
    ts.teardown().await;
}

/// Unless set otherwise the server keeps fifty versions of a file: the fifty-first
/// drops the first.
#[tokio::test]
async fn the_fifty_first_version_drops_the_first() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    for base in 1..=49 {
        file.add(base, b"more").await;
    }
    let ends = async || {
        let kept = file.said().await;
        (kept.len(), kept[0].0, kept[49].0)
    };
    assert_eq!(ends().await, (50, 50, 1), "fifty are kept");
    file.add(50, b"the fifty-first").await;
    assert_eq!(ends().await, (50, 51, 2));
    ts.teardown().await;
}

/// Versions stay across trash/restore and go for good when the board is purged.
#[tokio::test]
async fn versions_go_to_the_trash_and_for_good_with_their_board() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    attach(&ts.client, &file.board_id, &file.id).await;
    file.add(1, b"the second").await;
    file.restore(1, 2).await.check_ok();
    let kept = file.places(&ts).await;
    assert_eq!(kept.len(), 3);
    // Of other bytes: a blob that two boards hold does not go with one of them.
    let open = ContainerVisibility::Open;
    let other = file_on(&ts, open, "other.txt", b"other first").await;
    other.add(1, b"another").await;
    let others = other.places(&ts).await;

    let board_path = format!("{TEST_WS}/containers/{}", file.board_id);
    ts.client.delete(&board_path).await.check_no_content();
    ts.client.get(&file.list_path()).await.check_not_found();
    collect(&ts, 0).await;
    assert_eq!(remove_doomed(&ts, now_millis()).await.removed, 0);
    let back = format!("{board_path}/restore");
    ts.client.post(&back, &json!({})).await.check_ok();
    let all = [(3, true, Some(1)), (2, false, None), (1, false, None)];
    assert_eq!(file.said().await, all);
    assert_eq!(file.bytes_of(2).await, b"the second");
    file.add(3, b"the fourth").await;
    let kept = [kept, file.places(&ts).await].concat();

    ts.client.delete(&board_path).await.check_no_content();
    ts.app.store().purge_trash(i64::MAX).await.expect("purged");
    remove_doomed(&ts, now_millis()).await;
    assert!(stored(&ts, &kept).await.is_empty(), "{kept:?} went");
    assert_eq!(stored(&ts, &others).await, others);
    assert_eq!(other.said().await, [(2, true, None), (1, false, None)]);
    ts.teardown().await;
}

/// A file that no block shows goes with all its versions once it is collected; one a
/// block shows keeps them.
#[tokio::test]
async fn a_file_no_block_shows_is_collected_with_its_versions() {
    let ts = Setup::native().start().await.init_basic().await;
    let unshown = board_with_file(&ts).await;
    let shown = unshown.named(&unshown.next(b"shown first").await);
    attach(&ts.client, &shown.board_id, &shown.id).await;
    unshown.add(1, b"unshown second").await;
    shown.add(1, b"shown second").await;
    let gone = unshown.places(&ts).await;
    let kept = shown.places(&ts).await;
    assert_eq!((gone.len(), kept.len()), (2, 2));

    assert_eq!(collect(&ts, i64::MAX).await, 1);
    assert_eq!(remove_doomed(&ts, now_millis()).await.removed, 2);
    assert!(stored(&ts, &gone).await.is_empty(), "{gone:?} went");
    assert_eq!(stored(&ts, &kept).await, kept);
    ts.client.get(&unshown.list_path()).await.check_not_found();
    assert_eq!(shown.list().await.len(), 2);
    ts.teardown().await;
}

/// The object of an older version is held by its row: the comparison of the records
/// with the file storage finds nothing unrecorded, and a doomed place that a version
/// names is not removed.
#[tokio::test]
async fn the_objects_of_older_versions_are_recorded_and_held() {
    use fvoci_server::app::{UNRECORDED_MIN_AGE_MILLIS, Unrecorded};

    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    attach(&ts.client, &file.board_id, &file.id).await;
    for base in 1..=2 {
        file.add(base, b"more").await;
    }
    let kept = file.places(&ts).await;
    let later = now_millis() + 2 * UNRECORDED_MIN_AGE_MILLIS;
    let housekeeping = ts.app.housekeeping();
    let found = housekeeping.reconcile_files(Unrecorded::Doom, later).await;
    let found = found.expect("compared");
    assert_eq!(found.unrecorded.count, 0, "{found:?}");
    assert_eq!(found.missing.count, 0, "{found:?}");

    let oldest = kept[2].as_str();
    let store = ts.app.store();
    let held = store.held_objects(&[oldest], None).await.expect("asked");
    assert!(held.contains(oldest), "{held:?}");
    let marked = store.mark_writing(oldest, 0).await;
    marked.expect("marked, as a wrong call could");
    let removed = remove_doomed(&ts, now_millis()).await;
    assert_eq!((removed.removed, removed.kept), (0, 1));
    assert_eq!(file.bytes_of(1).await, b"first");
    ts.teardown().await;
}

/// A copy of a card takes the newest version of each file, as a file of its own with
/// one version; and an archive of the board carries the newest version only.
#[tokio::test]
async fn a_copy_and_an_archive_carry_the_newest_version_only() {
    let ts = Setup::native().start().await.init_basic().await;
    let file = board_with_file(&ts).await;
    attach(&ts.client, &file.board_id, &file.id).await;
    file.add(1, b"the second").await;
    let board_path = format!("{TEST_WS}/containers/{}", file.board_id);
    let export = bytes_at(&ts.client, &format!("{board_path}/archive/export")).await;
    let archive = zip::ZipArchive::new(std::io::Cursor::new(export));
    let mut archive = archive.expect("the export is an archive");
    let names = archive.file_names().filter_map(Result::ok);
    let names = names.filter(|name| name.ends_with(".txt"));
    let names: Vec<String> = names.map(std::borrow::Cow::into_owned).collect();
    assert_eq!(names.len(), 1, "one entry for the file: {names:?}");
    let mut carried = Vec::new();
    let mut entry = archive.by_name(&names[0]).expect("the entry");
    std::io::Read::read_to_end(&mut entry, &mut carried).expect("read");
    assert_eq!(carried, b"the second");

    let copy = format!("{board_path}/duplicate");
    let copy: Value = ts.client.post(&copy, &json!({})).await.created_json();
    let copy_id = copy["containers"][0]["id"].as_str().expect("the copy");
    let blocks = crate::blocks::blocks_of(&ts.client, copy_id).await;
    let copied = blocks.iter().find_map(Block::attachment_file);
    let copied = Versioned {
        board_id: copy_id.to_owned(),
        ..file.named(copied.expect("the copy's attachment"))
    };
    assert_ne!(copied.id, file.id);
    assert_eq!(copied.bytes().await, b"the second");
    assert_eq!(copied.said().await, [(1, true, None)]);
    ts.teardown().await;
}

/// A file of two versions as an older server recorded it, without its text: written to the
/// store and the file storage directly. Its stored name.
async fn recorded_versions(
    ts: &TestServer,
    store: &Store,
    board_id: &str,
    (owner, extension): (&str, &str),
    versions: [&[u8]; 2],
) -> String {
    let mut names = Vec::new();
    for mut bytes in versions {
        let stored_name = format!("{}{extension}", new_secret());
        let record = FileRecord {
            id: new_id(),
            container_id: board_id.to_owned(),
            path: format!("boards/20261118/{board_id}/{stored_name}"),
            stored_name: stored_name.clone(),
            name: format!("legacy{extension}"),
            extension: extension.to_owned(),
            size: i64::try_from(bytes.len()).expect("small"),
            created_at: 1,
            created_by: owner.to_owned(),
            ..FileRecord::default()
        };
        let written = ts.app.files().write(&record.path, &mut bytes).await;
        written.expect("written");
        store.save_file_record(&record).await.expect("recorded");
        names.push(stored_name);
    }
    let added = store.add_file_version(board_id, &names[0], 1, &names[1], owner);
    let added = added.await.expect("the version is written");
    assert!(matches!(added, VersionAdded::Written(_)), "{added:?}");
    names.swap_remove(0)
}

/// The versions of a file of another organization are not there, under whatever
/// workspace they are asked; and what removes the versions of one organization's files
/// leaves the other's.
#[tokio::test]
async fn the_versions_of_two_organizations_stay_apart() {
    let ts = Setup::native().start().await.init_basic().await;
    let (theirs, their_workspace, their_board) = crate::workspaces::another_organization(&ts).await;
    let members = theirs.get_members_for_container(&their_board).await;
    let owner = members.expect("their members")[0].user_id.clone();
    let kind = (owner.as_str(), ".txt");
    let versions = [&b"theirs"[..], b"theirs"];
    let name = recorded_versions(&ts, &theirs, &their_board, kind, versions).await;

    for workspace in [TEST_WORKSPACE_ID, &their_workspace] {
        let file = Versioned {
            client: &ts.client,
            workspace_id: workspace.to_owned(),
            board_id: their_board.clone(),
            id: name.clone(),
        };
        for path in [file.list_path(), file.version_path(1), file.diff_path(1, 2)] {
            ts.client.get(&path).await.check_not_found();
        }
        file.write(2, "x.txt").await.check_not_found();
        file.restore(1, 2).await.check_not_found();
    }

    // Our board goes for good with a versioned file of its own: theirs stay.
    let file = board_with_file(&ts).await;
    file.add(1, b"ours").await;
    let ours = file.places(&ts).await;
    let board_path = format!("{TEST_WS}/containers/{}", file.board_id);
    ts.client.delete(&board_path).await.check_no_content();
    ts.app.store().purge_trash(i64::MAX).await.expect("purged");
    collect(&ts, 0).await;
    remove_doomed(&ts, now_millis()).await;
    assert!(stored(&ts, &ours).await.is_empty(), "{ours:?} went");
    let kept = theirs.file_versions(&their_board, &name).await;
    let kept = kept.expect("their versions").into_iter();
    let kept: Vec<String> = kept.map(|version| version.path).collect();
    assert_eq!(kept.len(), 2);
    assert_eq!(stored(&ts, &kept).await, kept);
    ts.teardown().await;
}

// -- comparing two versions ---------------------------------------------------------------

/// A new file of the board with these two versions.
async fn two_versions<'a>(
    ts: &'a TestServer,
    board_id: &str,
    name: &str,
    [first, second]: [&[u8]; 2],
) -> Versioned<'a> {
    let place = (TEST_WORKSPACE_ID, board_id);
    let file = Versioned::upload(&ts.client, place, name, first).await;
    file.add(1, second).await;
    file
}

async fn open_board(ts: &TestServer) -> String {
    let open = ContainerVisibility::Open;
    ts.create_board(TEST_WORKSPACE_ID, open).await.id
}

/// Checks how many lines a comparison says were added and removed.
#[track_caller]
fn check_counts(diff: &Value, added: i64, removed: i64) {
    assert_eq!(diff["supported"], true, "{diff}");
    assert_eq!(diff["addedLines"], added, "{diff}");
    assert_eq!(diff["removedLines"], removed, "{diff}");
}

/// Comparing v1 and v2 of `.hwp`, `.hwpx`, `.docx`, and `.doc` attachments returns accurate
/// structured Korean paragraph diffs (forward, reverse, same-version, and post-restore).
#[tokio::test]
async fn diff_file_versions_compares_hwp_hwpx_docx_and_doc_korean_paragraphs() {
    let ts = Setup::native().start().await.init_basic().await;
    let board_id = open_board(&ts).await;
    let before = ["제1조 목적", "초판 문단입니다.", "공통 맺음말"];
    let after = [
        "제1조 목적",
        "개정된 문단입니다.",
        "새로 추가된 특약입니다.",
        "공통 맺음말",
    ];
    let doc = |paragraphs: &[&str]| {
        let text = format!("{}\r", paragraphs.join("\r"));
        let pieces = [DocPiece::Utf16(&text)];
        build_doc(&pieces, DocTable::Table1, DocProtection::Plain)
    };
    let texts = [&before[..], &after[..]];
    for (name, [first, second]) in [
        ("규정.hwp", texts.map(build_simple_hwp)),
        ("규정.hwpx", texts.map(build_simple_hwpx)),
        ("규정.docx", texts.map(build_simple_docx)),
        ("규정.doc", texts.map(doc)),
    ] {
        let file = two_versions(&ts, &board_id, name, [&first, &second]).await;
        let forward = file.diff(1, 2).await;
        assert_eq!(forward["fromVersion"], 1, "{name}");
        assert_eq!(forward["toVersion"], 2, "{name}");
        assert_eq!(forward["truncated"], false, "{name}");
        check_counts(&forward, 2, 1);
        // Removed precedes added, in exact unified diff order.
        let lines = forward["hunks"][0]["lines"].as_array().expect("lines");
        let line = |line: &Value| (line["kind"].clone(), line["text"].clone());
        let lines: Vec<(Value, Value)> = lines.iter().map(line).collect();
        let expected = [
            ("equal", before[0]),
            ("removed", before[1]),
            ("added", after[1]),
            ("added", after[2]),
            ("equal", before[2]),
        ];
        let expected = expected.map(|(kind, text)| (json!(kind), json!(text)));
        assert_eq!(lines, expected, "{name}");

        check_counts(&file.diff(2, 1).await, 1, 2);
        let same = file.diff(2, 2).await;
        check_counts(&same, 0, 0);
        assert_eq!(same["hunks"], json!([]), "{name}");
        file.restore(1, 2).await.check_ok();
        let restored = file.diff(1, 3).await;
        assert_eq!(restored["hunks"], json!([]), "{name}: v3 matches v1");
    }
    ts.teardown().await;
}

/// Versions saved with empty `search_text` lazily extract text from object storage and
/// backfill the store, while corrupt/encrypted/missing objects fail open without error.
#[tokio::test]
async fn diff_file_versions_lazy_backfills_empty_search_text_and_fails_open() {
    let ts = Setup::native().start().await.init_basic().await;
    let board_id = open_board(&ts).await;
    let owner = ts.client.me().await.id;
    let access = ts.app.store().resolve_workspace(&owner, TEST_WORKSPACE_ID);
    let org_id = access.await.expect("resolve").expect("access").org_id;
    let store = ts.app.store().for_org(&org_id).expect("org store");

    let first = build_simple_docx(&["지연 추출 1판", "공통 줄"]);
    let second = build_simple_docx(&["지연 추출 2판", "공통 줄"]);
    let kind = (owner.as_str(), ".docx");
    let id = recorded_versions(&ts, &store, &board_id, kind, [&first, &second]).await;
    let legacy = Versioned {
        client: &ts.client,
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        board_id: board_id.clone(),
        id,
    };
    let texts = async |file: &Versioned<'_>| {
        let pair = store.file_version_pair(&board_id, &file.id, 1, 2).await;
        let pair = pair.expect("the pair of versions");
        let place = pair.from.version.path;
        (place, [pair.from.search_text, pair.to.search_text])
    };
    check_counts(&legacy.diff(1, 2).await, 1, 1);
    let (_, [from, to]) = texts(&legacy).await;
    for (text, says) in [(from, "지연 추출 1판"), (to, "지연 추출 2판")] {
        let text = text.expect("filled in");
        assert!(text.contains(says), "{text}");
    }

    // Encrypted/corrupt uploads are cached as confirmed empty `Some("")` (not `None`),
    // preventing repeated 32 MiB object re-reads on subsequent diff requests.
    let encrypted = build_hwp(1 | (1 << 1), &[&hwp_para_text("암호화 비밀문서")]);
    let versions = [&encrypted[..], b"corrupt-not-hwp"];
    let unreadable = two_versions(&ts, &board_id, "secret.hwp", versions).await;
    let (place, [from, to]) = texts(&unreadable).await;
    assert_eq!(from.as_deref(), Some(""), "encrypted: extracted empty");
    assert_eq!(to.as_deref(), Some(""), "corrupt: extracted empty");
    // Overwrite underlying object with readable text to prove cached `""` skips storage.
    let readable = build_simple_docx(&["절대 읽히면 안 됨"]);
    let replaced = ts.app.files().replace(&place, readable.into()).await;
    replaced.expect("overwrite object");
    let diff = unreadable.diff(1, 2).await;
    assert_eq!(diff["supported"], true);
    assert_eq!(diff["hunks"], json!([]));
    ts.teardown().await;
}

/// Two >128 KiB (<2,000 lines) documents sharing an identical first 128 KiB prefix but
/// differing after 128 KiB must preserve `truncated: true` from extraction & storage. Ones
/// of more lines than an answer holds return bounded hunks with `truncated: true`.
#[tokio::test]
async fn diff_file_versions_of_large_documents_are_bounded_and_say_truncated() {
    use fvoci_server::file_text::MAX_DIFF_OUTPUT_LINES;

    let ts = Setup::native().start().await.init_basic().await;
    let board_id = open_board(&ts).await;
    let docx = |paragraphs: &[String]| {
        let paragraphs: Vec<&str> = paragraphs.iter().map(String::as_str).collect();
        build_simple_docx(&paragraphs)
    };
    // 200 paragraphs × ~750 bytes UTF-8 Hangul ≈ 150 KiB (> 128 KiB) while < 2,000 lines.
    let prefix = "가나다라마바사아자차".repeat(25);
    let shared = (0..200).map(|index| format!("항목{index:03} {prefix}"));
    let shared: Vec<String> = shared.collect();
    let [first, second] = ["문서 말미 초판 전용 조항", "문서 말미 개정 전용 조항"]
        .map(|tail| docx(&[shared.clone(), vec![tail.to_owned()]].concat()));
    let file = two_versions(&ts, &board_id, "large.docx", [&first, &second]).await;
    let diff = file.diff(1, 2).await;
    assert_eq!(diff["supported"], true, "{diff}");
    assert_eq!(diff["truncated"], true, "only the tail changed: {diff}");
    assert_eq!(diff["hunks"], json!([]), "{diff}");

    let [first, second] = ["초판", "개정"].map(|edition| {
        let lines = (0..2_300).map(|index| format!("{edition}-항목-{index}"));
        docx(&lines.collect::<Vec<_>>())
    });
    let file = two_versions(&ts, &board_id, "big.docx", [&first, &second]).await;
    let diff = file.diff(1, 2).await;
    assert_eq!(diff["supported"], true);
    assert_eq!(diff["truncated"], true);
    let hunks = diff["hunks"].as_array().expect("hunks").iter();
    let lines = hunks.map(|hunk| hunk["lines"].as_array().map_or(0, Vec::len));
    let lines: usize = lines.sum();
    assert!(lines <= MAX_DIFF_OUTPUT_LINES, "bounded output lines");
    assert!(lines > 0, "still returns bounded coarse diff lines");
    ts.teardown().await;
}

/// Saturating the diff concurrency semaphore applies 503 backpressure instead of unbounded work.
#[tokio::test]
async fn diff_file_versions_enforces_concurrency_semaphore_backpressure() {
    let ts = Setup::native().start().await.init_basic().await;
    let board_id = open_board(&ts).await;
    let [first, second] =
        ["세마포어 초판", "세마포어 개정판"].map(|text| build_simple_docx(&[text]));
    let file = two_versions(&ts, &board_id, "busy.docx", [&first, &second]).await;
    let permits = ts.app.file_version_diff_permits();
    let all = u32::try_from(permits.available_permits()).expect("permits");
    let held = permits.acquire_many_owned(all).await.expect("acquire all");
    let refused = ts.client.get(&file.diff_path(1, 2)).await;
    refused.check_status(StatusCode::SERVICE_UNAVAILABLE);
    drop(held);
    check_counts(&file.diff(1, 2).await, 1, 1);
    ts.teardown().await;
}

/// Binary files return `supported: false`, and missing/invalid/pruned versions return 404.
#[tokio::test]
async fn diff_file_versions_binary_invalid_and_pruned() {
    let setup = Setup::native().configure(|config| config.max_file_versions = 2);
    let ts = setup.start().await.init_basic().await;
    let board_id = open_board(&ts).await;
    let versions = [&b"\x89PNG\r\n\x1a\nv1"[..], b"\x89PNG\r\n\x1a\nv2"];
    let file = two_versions(&ts, &board_id, "img.png", versions).await;
    let diff = file.diff(1, 2).await;
    assert_eq!(diff["supported"], false);
    assert_eq!(diff["truncated"], false);
    assert_eq!(diff["hunks"], json!([]));
    for (from, to) in [("0", "1"), ("-1", "2"), ("abc", "2"), ("1", "99")] {
        let response = ts.client.get(&file.diff_path(from, to)).await;
        response.check_not_found();
    }
    file.add(2, b"\x89PNG\r\n\x1a\nv3").await;
    let pruned = ts.client.get(&file.diff_path(1, 3)).await;
    pruned.check_not_found();
    ts.teardown().await;
}

/// Diff endpoint enforces authentication, expired sessions, public-link blocking, private
/// container boundaries, and processing suspension.
#[tokio::test]
async fn diff_file_versions_enforces_auth_public_link_private_and_suspension() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let [first, second] = ["비공개 초판", "비공개 개정판"].map(|text| build_simple_hwpx(&[text]));
    let private = file_on(&ts, ContainerVisibility::Private, "priv.hwpx", &first).await;
    private.add(1, &second).await;
    let path = private.diff_path(1, 2);
    let anonymous = ts.anonymous();
    anonymous.get(&path).await.check_unauthorized();
    let expired = ts.client_with_token("expired-or-bogus-session");
    expired.get(&path).await.check_unauthorized();
    ts.client2.get(&path).await.check_not_found();
    let token = ts.share(&private.board_id).await;
    let by_link = anonymous.get(&format!("{path}?readToken={token}")).await;
    by_link.check_unauthorized();

    let open = file_on(&ts, ContainerVisibility::Open, "open.hwpx", &first).await;
    open.add(1, &second).await;
    let path = open.diff_path(1, 2);
    ts.client2.get(&path).await.check_ok();
    let user2_id = ts.client2.me().await.id;
    let confirm = json!({"password": PASSWORD});
    let confirmed = ts.client.post("/users/me/password/confirm", &confirm).await;
    confirmed.check_no_content();
    let session = confirmed.session_cookie();
    let operator = ts.client_with_token(&session.expect("confirmed session cookie"));
    let suspension = json!({"suspended": true, "reason": "diff suspension boundary test"});
    let route = format!("/operator/users/{user2_id}/suspension");
    operator.post(&route, &suspension).await.check_ok();
    let refused = ts.login("user2", PASSWORD).await.get(&path).await;
    refused.check_forbidden();
    assert_eq!(refused.error_reason(), "processing_suspended");
    ts.teardown().await;
}

/// Personal space & diary attachments stay isolated from other users and personal API tokens.
#[tokio::test]
async fn diff_file_versions_isolates_personal_space_and_diary() {
    let ts = Setup::native().start().await.init_basic().await;
    let own = crate::own_space::own_workspace(&ts.client).await;
    let diaries = format!("/w/{}/diaries", own.id);
    let title = json!({"title": "개인 일기"});
    let diary: Value = ts.client.post(&diaries, &title).await.created_json();
    let place = (own.id.as_str(), diary["id"].as_str().expect("diary id"));
    let [first, second] =
        ["오늘의 비밀 일기 초판", "오늘의 비밀 일기 수정본"].map(|text| build_simple_hwpx(&[text]));
    let file = Versioned::upload(&ts.client, place, "diary.hwpx", &first).await;
    file.add(1, &second).await;
    check_counts(&file.diff(1, 2).await, 1, 1);
    let path = file.diff_path(1, 2);
    ts.client2.get(&path).await.check_not_found();

    let token = json!({"name": "diary-guard", "scope": "read", "allowPersonalSpace": true,
        "password": PASSWORD});
    let issued = ts.client.post("/users/me/api-tokens", &token).await;
    let issued: fvoci_model::IssuedApiToken = issued.created_json();
    let by_token = ts.client_with_token(&issued.token).get(&path).await;
    by_token.check_not_found();
    ts.teardown().await;
}

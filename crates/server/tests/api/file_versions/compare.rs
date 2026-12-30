//! Comparing two versions of a file: the paragraphs of the documents it reads, what it
//! does with a version that has no text yet, its bounds, and who may ask.

use fvoci_model::ContainerVisibility;
use fvoci_server::file_text::fixtures::{
    DocPiece, DocProtection, DocTable, build_doc, build_hwp, build_simple_docx, build_simple_hwp,
    build_simple_hwpx, hwp_para_text,
};
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::{Versioned, file_on, recorded_versions};
use crate::common::{PASSWORD, Setup, TEST_WORKSPACE_ID, TestServer};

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

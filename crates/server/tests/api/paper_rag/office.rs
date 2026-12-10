//! Office documents in the paper library (`.docx`, `.hwpx`, `.hwp`): read by their bytes
//! into passages the library's search finds, Hangul ones gated by `can_use_hwp_rag` under
//! `entitlements = on` (never by a tier's name, never less for a paid organization of one
//! seat), their passages gone with an overwrite, a move to another kind of name and a
//! delete, and nothing of a diary's files ever queued.

use fvoci_model::EntitlementMode;
use fvoci_model::paper::passages::PieceKind;
use fvoci_model::paper::{IngestStatus, SkipReason};
use fvoci_server::file_text::fixtures::{
    build_encrypted_docx_cfb, build_simple_docx, build_simple_hwp, build_simple_hwpx,
};
use fvoci_store::paper::NodeIngestInfo;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use super::{dav_put_ok, drain_dav_nodes, resolve_test_org_id};
use crate::common::{Client, Setup, TEST_WS, TestServer};
use crate::dav_client::{dav_send, issue_dav_token};

const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

/// The id of the file `name` of `user_id`'s personal drive.
async fn node_id(ts: &TestServer, org_id: &str, user_id: &str, name: &str) -> String {
    let store = ts.app.store().for_org(org_id).expect("org store");
    let root = store.ensure_personal_root(user_id).await.expect("root");
    store
        .resolve_dav_path(&root.id, &[name])
        .await
        .expect("lookup")
        .target
        .unwrap_or_else(|| panic!("no file {name}"))
        .id
}

async fn info(ts: &TestServer, org_id: &str, node: &str) -> NodeIngestInfo {
    let store = ts.app.store().for_org(org_id).expect("org store");
    store
        .get_library_ingest_info(node)
        .await
        .expect("ingest info")
}

async fn hits(client: &Client, query: &str) -> Vec<Value> {
    let found: Value = client
        .get(&format!("{TEST_WS}/library/search?q={query}"))
        .await
        .ok_json();
    found["hits"].as_array().expect("hits").clone()
}

/// Puts each `(name, bytes)` in the personal drive and waits for the worker to settle
/// them; gives back their ids in order.
async fn put_and_settle(
    ts: &TestServer,
    token: &str,
    ids: (&str, &str),
    files: &[(&str, Vec<u8>)],
) -> Vec<String> {
    let (org_id, user_id) = ids;
    let mut nodes = Vec::with_capacity(files.len());
    for (name, bytes) in files {
        dav_put_ok(
            ts,
            token,
            &format!("/dav/personal/{name}"),
            bytes.clone(),
            DOCX,
        )
        .await;
        nodes.push(node_id(ts, org_id, user_id, name).await);
    }
    drain_dav_nodes(ts, org_id, &nodes).await;
    nodes
}

async fn dav_token(ts: &TestServer, org_id: &str) -> String {
    issue_dav_token(
        &ts.client,
        json!({"name": "office", "scopes": ["dav"], "orgId": org_id}),
    )
    .await
    .token
}

#[tokio::test]
async fn office_documents_are_read_by_their_bytes_into_searchable_passages() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    // 검색 decomposed into conjoining jamo, as a Mac writes it.
    let decomposed = "\u{1100}\u{1165}\u{11B7}\u{1109}\u{1162}\u{11A8} 성능 평가";
    let long = "변환기 주의 집중 실험 ".repeat(400);
    let word97 = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 not hangul at all".to_vec();
    let files = [
        (
            "report.docx",
            build_simple_docx(&["Transformer attention ablation", &long]),
        ),
        (
            "보고서.hwpx",
            build_simple_hwpx(&["형태소 분석기 비교 결과"]),
        ),
        ("안건.hwp", build_simple_hwp(&[decomposed])),
        ("disguised.pdf", build_simple_hwp(&["위장한 한글 문서"])),
        ("old.docx", word97),
        ("pictures.docx", build_simple_docx(&[])),
        ("locked.docx", build_encrypted_docx_cfb()),
    ];
    let nodes = put_and_settle(&ts, &token, (&org_id, &alice), &files).await;

    for node in &nodes[..4] {
        let read = info(&ts, &org_id, node).await;
        assert_eq!(read.status, IngestStatus::Done, "{node}: {read:?}");
        assert!(read.page_count >= 1);
        assert_eq!(
            read.piece_kind,
            Some(PieceKind::Passage),
            "by its bytes: {read:?}"
        );
        assert!(!read.truncated);
    }
    for (node, reason) in [
        (&nodes[5], SkipReason::ScannedNoText),
        (&nodes[6], SkipReason::Encrypted),
    ] {
        let read = info(&ts, &org_id, node).await;
        assert_eq!(read.status, IngestStatus::Skipped, "{read:?}");
        assert_eq!(read.skip_reason, Some(reason));
    }
    assert!(
        info(&ts, &org_id, &nodes[0]).await.page_count > 1,
        "long text is cut"
    );
    let old = info(&ts, &org_id, &nodes[4]).await;
    assert_eq!(old.status, IngestStatus::Skipped);
    assert_eq!(old.skip_reason, Some(SkipReason::UnsupportedFormat));

    for query in ["ablation", "형태소", "검색", "위장한"] {
        let found = hits(&ts.client, query).await;
        assert_eq!(found.len(), 1, "{query}: {found:?}");
        let snippet = found[0]["snippet"].as_str().expect("snippet");
        assert!(!snippet.contains('\u{1100}'), "snippets are NFC: {snippet}");
        assert_eq!(
            found[0]["pieceKind"], "passage",
            "{query}: told by the bytes"
        );
    }
    ts.teardown().await;
}

/// Grants `body` to the organization as the operator.
async fn set_plan(op: &Client, org_id: &str, body: Value) {
    crate::plans::grant(op, org_id, &body).await.check_ok();
}

#[tokio::test]
async fn hangul_documents_follow_can_use_hwp_rag_by_their_bytes_and_docx_never_does() {
    let ts = Setup::native()
        .configure(crate::plans::on)
        .start()
        .await
        .init_basic()
        .await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    let ids = (org_id.as_str(), alice.as_str());
    let files = [
        ("a.hwp", build_simple_hwp(&["회의록 초안"])),
        ("b.hwpx", build_simple_hwpx(&["예산안 검토"])),
        ("renamed.docx", build_simple_hwp(&["계약서 원본"])),
        ("plain.docx", build_simple_docx(&["출장비 정산"])),
    ];
    let nodes = put_and_settle(&ts, &token, ids, &files).await;
    for node in &nodes[..3] {
        let read = info(&ts, &org_id, node).await;
        assert_eq!(
            read.skip_reason,
            Some(SkipReason::PlanLimit),
            "FREE: {read:?}"
        );
    }
    assert_eq!(
        info(&ts, &org_id, &nodes[3]).await.status,
        IngestStatus::Done
    );
    assert_eq!(
        hits(&ts.client, "출장비").await.len(),
        1,
        ".docx on every plan"
    );
    assert!(
        hits(&ts.client, "계약서").await.is_empty(),
        "a renamed .hwp is gated"
    );

    // An override on FREE lifts it, and what the plan kept out is queued again. The
    // operator is the same user, whose confirmed password rotated the session.
    let op = crate::plans::operator(&ts, &ts.client).await;
    let pilot = json!({"overrides": {"canUseHwpRag": true}, "reason": "HWP RAG pilot"});
    set_plan(&op, &org_id, pilot).await;
    drain_dav_nodes(&ts, &org_id, &nodes).await;
    for node in &nodes {
        assert_eq!(info(&ts, &org_id, node).await.status, IngestStatus::Done);
    }
    assert_eq!(hits(&op, "계약서").await.len(), 1);

    // A paid organization of one seat keeps every capability of its tier.
    let one_seat = json!({"tier": "edu_pro", "billingMode": "per_seat", "licensedSeats": 1,
        "overrides": {}, "reason": "one seat"});
    set_plan(&op, &org_id, one_seat).await;
    let seat = put_and_settle(
        &ts,
        &token,
        ids,
        &[("seat.hwp", build_simple_hwp(&["인사 발령"]))],
    )
    .await;
    assert_eq!(
        info(&ts, &org_id, &seat[0]).await.status,
        IngestStatus::Done
    );

    // Back on FREE without the override, a new Hangul file is kept out again.
    set_plan(
        &op,
        &org_id,
        json!({"tier": "free", "overrides": {}, "reason": "back"}),
    )
    .await;
    let free = put_and_settle(
        &ts,
        &token,
        ids,
        &[("late.hwpx", build_simple_hwpx(&["공문 발송"]))],
    )
    .await;
    let late = info(&ts, &org_id, &free[0]).await;
    assert_eq!(late.skip_reason, Some(SkipReason::PlanLimit));
    ts.teardown().await;
}

#[tokio::test]
async fn hangul_documents_are_read_on_every_plan_with_the_entitlements_off() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    let files = [("off.hwp", build_simple_hwp(&["공문 초안"]))];
    let nodes = put_and_settle(&ts, &token, (&org_id, &alice), &files).await;
    assert_eq!(
        info(&ts, &org_id, &nodes[0]).await.status,
        IngestStatus::Done
    );
    ts.teardown().await;
}

#[tokio::test]
async fn what_the_plans_kept_out_is_read_once_the_plans_are_off() {
    let ts = Setup::native()
        .configure(crate::plans::on)
        .start()
        .await
        .init_basic()
        .await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    // Past the office text bound, and packing too little to be taken for a ZIP bomb.
    let long = (0..200_000).fold(String::new(), |mut text, i| {
        text.push_str("문단 ");
        text.push_str(&i.to_string());
        text.push(' ');
        text
    });
    let files = [
        ("kept.hwp", build_simple_hwp(&["회의록 초안"])),
        ("long.hwpx", build_simple_hwpx(&[long.as_str()])),
    ];
    let nodes = put_and_settle(&ts, &token, (&org_id, &alice), &files).await;
    for node in &nodes {
        let read = info(&ts, &org_id, node).await;
        assert_eq!(read.skip_reason, Some(SkipReason::PlanLimit), "{read:?}");
    }

    // The server started again with `entitlements = off`: no grant comes.
    ts.app.store().set_entitlement_mode(EntitlementMode::Off);
    drain_dav_nodes(&ts, &org_id, &nodes).await;
    let kept = info(&ts, &org_id, &nodes[0]).await;
    assert_eq!(kept.status, IngestStatus::Done, "{kept:?}");
    let long = info(&ts, &org_id, &nodes[1]).await;
    assert_eq!(long.status, IngestStatus::Done, "{long:?}");
    assert!(long.truncated, "a cut is recorded: {long:?}");
    ts.teardown().await;
}

async fn dav(ts: &TestServer, token: &str, method: &str, path: &str, headers: &[(&str, &str)]) {
    let answer = dav_send(&ts.base_url, method, path, Some(token), headers, Vec::new()).await;
    assert!(
        answer.status.is_success(),
        "{method} {path}: {}",
        answer.status
    );
}

/// An overwrite and a move to a name that is no office document take the passages
/// away; a delete puts the file in the Trash, out of the search, a restore brings it
/// back, and a purge takes its passages for good.
#[tokio::test]
async fn an_overwrite_a_move_out_and_a_delete_take_the_passages_with_them() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    let ids = (org_id.as_str(), alice.as_str());
    let first = [("notes.docx", build_simple_docx(&["첫째판 문장"]))];
    put_and_settle(&ts, &token, ids, &first).await;
    assert_eq!(hits(&ts.client, "첫째판").await.len(), 1);

    let second = [("notes.docx", build_simple_docx(&["둘째판 문장"]))];
    let nodes = put_and_settle(&ts, &token, ids, &second).await;
    assert!(
        hits(&ts.client, "첫째판").await.is_empty(),
        "the overwrite purges"
    );
    assert_eq!(hits(&ts.client, "둘째판").await.len(), 1);

    let moving = [("destination", "/dav/personal/notes.txt")];
    dav(&ts, &token, "MOVE", "/dav/personal/notes.docx", &moving).await;
    assert!(
        hits(&ts.client, "둘째판").await.is_empty(),
        "a move to .txt purges"
    );
    assert_eq!(
        info(&ts, &org_id, &nodes[0]).await.status,
        IngestStatus::None
    );

    let third = [("again.hwpx", build_simple_hwpx(&["셋째판 문장"]))];
    let trashed = put_and_settle(&ts, &token, ids, &third).await;
    assert_eq!(hits(&ts.client, "셋째판").await.len(), 1);
    dav(&ts, &token, "DELETE", "/dav/personal/again.hwpx", &[]).await;
    assert!(
        hits(&ts.client, "셋째판").await.is_empty(),
        "a file in the Trash is out of the search"
    );
    let in_trash = format!("{TEST_WS}/trash/files/{}", trashed[0]);
    ts.client
        .post(&format!("{in_trash}/restore?scope=personal"), &json!({}))
        .await
        .check_no_content();
    assert_eq!(
        hits(&ts.client, "셋째판").await.len(),
        1,
        "a restore brings it back"
    );
    dav(&ts, &token, "DELETE", "/dav/personal/again.hwpx", &[]).await;
    ts.client
        .delete(&format!("{in_trash}?scope=personal"))
        .await
        .check_no_content();
    let store = ts.app.store().for_org(&org_id).expect("org store");
    assert_eq!(
        store.count_rows("library_pages").await.expect("count"),
        0,
        "a purge takes the passages"
    );
    ts.teardown().await;
}

#[tokio::test]
async fn a_diarys_office_files_are_never_queued_or_found() {
    let ts = Setup::native().start().await.init_basic().await;
    let own = crate::own_space::own_workspace(&ts.client).await;
    let ws = format!("/w/{}", own.id);
    let diary = crate::diaries::a_diary(&ts.client, &ws).await;
    let diary_id = crate::diaries::last_of(&diary);
    for (name, bytes) in [
        ("일기.docx", build_simple_docx(&["오늘의 비밀 일기"])),
        ("일기.hwp", build_simple_hwp(&["오늘의 비밀 일기"])),
    ] {
        let part = reqwest::multipart::Part::bytes(bytes).file_name(name);
        let path = format!("{ws}/containers/{diary_id}/files");
        let request = ts.client.request(Method::POST, &path);
        let uploaded =
            Client::send(request.multipart(reqwest::multipart::Form::new().part("file", part)))
                .await;
        assert_eq!(uploaded.status, StatusCode::CREATED, "{name}");
    }
    let stop = tokio_util::sync::CancellationToken::new();
    fvoci_server::app::tend_paper_ingest(&ts.app, &stop)
        .await
        .expect("the worker drains");
    let store = ts.app.store().for_org(&own.org_id).expect("org store");
    assert_eq!(
        store
            .count_rows("library_ingest_jobs")
            .await
            .expect("count"),
        0
    );
    assert_eq!(store.count_rows("library_pages").await.expect("count"), 0);
    let found: Value = ts
        .client
        .get(&format!("{ws}/library/search?q=비밀"))
        .await
        .ok_json();
    assert_eq!(found["hits"], json!([]), "{found}");
    ts.teardown().await;
}

/// An office document's passages are found by the workspace's one search as a paper
/// (26A, as merge train 8 put the two together), and not once its file is in the Trash.
#[tokio::test]
async fn the_one_search_finds_an_office_document_and_not_from_the_trash() {
    let ts = crate::content_search::started().await;
    let (alice, org_id) = resolve_test_org_id(&ts).await;
    let token = dav_token(&ts, &org_id).await;
    let ids = (org_id.as_str(), alice.as_str());
    let files = [("minutes.docx", build_simple_docx(&["형태소 색인 회의록"]))];
    put_and_settle(&ts, &token, ids, &files).await;
    let ask = [("q", "색인"), ("scope", "papers")];
    let search = crate::content_search::search_with;
    let found: Vec<Value> = search(&ts.client, TEST_WS, &ask).await.ok_json();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["kind"], "paper", "{found:?}");
    dav(&ts, &token, "DELETE", "/dav/personal/minutes.docx", &[]).await;
    let found: Vec<Value> = search(&ts.client, TEST_WS, &ask).await.ok_json();
    assert!(
        found.is_empty(),
        "a file in the Trash is not found: {found:?}"
    );
    ts.teardown().await;
}

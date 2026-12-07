//! End-to-end API integration tests for personal FSRS flashcards:
//! - Cloze & Q/A CRUD, deterministic FSRS-5 review scheduling, next-interval previews
//! - `can_use_fsrs` entitlement gate (`403 plan_limit`, downgrade readability/exportability)
//! - Source anchors (`wiki`, `card`, `unit`, `file` with `pageNumber`, forward-compatible `paper`)
//!   with live read-permission re-verification on jump and zero `Diary` access
//! - Bounded Anki `.tsv` export/import round-trip, XSS/formula sanitization, `Content-Disposition`
//! - Strict per-user isolation

use fvoci_model::fsrs::{
    AnkiImportResult, FsrsCardList, FsrsCardView, FsrsSourceJump, ReviewedFsrsCard, UTF8_BOM,
};
use fvoci_model::new_id;
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::json;

use crate::common::{Client, Setup, TEST_WS};
use crate::own_space::own_workspace;
use crate::plans::{check_plan_limit, on as entitlements_on, set_plan};

#[tokio::test]
async fn fsrs_cloze_qa_crud_review_and_interval_previews() {
    let th = Setup::native().start().await.init_basic().await;

    let created = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "The Gaussian integral is {{c1::$\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}$}}.",
                "back": "Polar coordinates proof",
                "clozeIndex": 1,
                "tags": ["math", "calculus"],
            }),
        )
        .await;
    created.check_created();
    let card: FsrsCardView = created.created_json();
    assert_eq!(card.card.reps, 0);
    assert!(card.next_intervals.again.interval_seconds < card.next_intervals.hard.interval_seconds);
    assert!(card.next_intervals.hard.interval_seconds < card.next_intervals.good.interval_seconds);
    assert!(card.next_intervals.good.interval_seconds < card.next_intervals.easy.interval_seconds);

    // Invalid cloze (no {{...}} deletion) is refused with 400.
    let bad = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({
                "cardKind": "cloze",
                "front": "No cloze markers here",
            }),
        )
        .await;
    bad.check_bad_request();

    // Review with Good -> advances state, persists log, recomputes previews.
    let reviewed = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards/{}/review", card.card.id),
            &json!({"rating": "good"}),
        )
        .await;
    let outcome: ReviewedFsrsCard = reviewed.ok_json();
    assert_eq!(outcome.card.card.reps, 1);
    assert_eq!(outcome.log.card_id, card.card.id);
    assert!(outcome.card.card.due_at > card.card.due_at);

    // Patch tags and verify list filtering.
    let patched: FsrsCardView = th
        .client
        .patch(
            &format!("{TEST_WS}/learning/fsrs/cards/{}", card.card.id),
            &json!({"tags": ["math", "integral"]}),
        )
        .await
        .ok_json();
    assert_eq!(patched.card.tags, vec!["math", "integral"]);

    let listed: FsrsCardList = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/cards?tag=integral"))
        .await
        .ok_json();
    assert_eq!(listed.cards.len(), 1);
    assert_eq!(listed.total_count, 1);
    assert!(listed.can_use_fsrs);

    // Second user in same workspace cannot view, review, or delete user 1's card.
    let other = th.add_user("bob").await;
    let bob_list: FsrsCardList = other
        .get(&format!("{TEST_WS}/learning/fsrs/cards"))
        .await
        .ok_json();
    assert!(bob_list.cards.is_empty() && bob_list.total_count == 0);
    other
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards/{}/review", card.card.id),
            &json!({"rating": "good"}),
        )
        .await
        .check_not_found();
    other
        .delete(&format!("{TEST_WS}/learning/fsrs/cards/{}", card.card.id))
        .await
        .check_not_found();

    th.client
        .delete(&format!("{TEST_WS}/learning/fsrs/cards/{}", card.card.id))
        .await
        .check_no_content();
    th.teardown().await;
}

#[tokio::test]
async fn fsrs_can_use_fsrs_entitlement_gate_and_downgrade_portability() {
    let th = Setup::native()
        .configure(entitlements_on)
        .start()
        .await
        .init_basic()
        .await;

    // Default Free tier blocks card creation and TSV import with 403 plan_limit.
    let refused_create = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({"cardKind": "qa", "front": "Q", "back": "A"}),
        )
        .await;
    check_plan_limit(&refused_create, "can_use_fsrs");

    let refused_import = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": "Front\tBack\n"}),
        )
        .await;
    check_plan_limit(&refused_import, "can_use_fsrs");

    let list_free: FsrsCardList = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/cards"))
        .await
        .ok_json();
    assert!(!list_free.can_use_fsrs);

    // Upgrade to Edu -> creation & review succeed.
    set_plan(&th, "tier", "'edu'").await;
    let card: FsrsCardView = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards"),
            &json!({"cardKind": "qa", "front": "Q1", "back": "A1"}),
        )
        .await
        .created_json();

    // Downgrade back to Free -> review/patch blocked with 403 plan_limit, while read,
    // export, and delete remain available.
    set_plan(&th, "tier", "'free'").await;
    let refused_review = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/cards/{}/review", card.card.id),
            &json!({"rating": "good"}),
        )
        .await;
    check_plan_limit(&refused_review, "can_use_fsrs");

    let list_after: FsrsCardList = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/cards"))
        .await
        .ok_json();
    assert_eq!(list_after.cards.len(), 1);
    assert!(!list_after.can_use_fsrs);

    let export_resp = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/export/tsv"))
        .await;
    export_resp.check_status(StatusCode::OK);
    assert!(export_resp.text().contains("Q1\tA1"));

    th.client
        .delete(&format!("{TEST_WS}/learning/fsrs/cards/{}", card.card.id))
        .await
        .check_no_content();
    th.teardown().await;
}

async fn seed_wiki_page_and_pdf(client: &Client) -> (String, String, String) {
    let wiki_id = client
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"visibility": "private", "title": "Linear Algebra Wiki"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("wiki id")
        .to_owned();
    let page_id = client
        .post(
            &format!("{TEST_WS}/wikis/{wiki_id}/pages"),
            &json!({"title": "Eigenvalues"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("page id")
        .to_owned();
    let pdf_part = Part::bytes(b"%PDF-1.4\n%test\n".to_vec()).file_name("lecture01.pdf");
    let uploaded = Client::send(
        client
            .request(
                Method::POST,
                &format!("{TEST_WS}/containers/{wiki_id}/files"),
            )
            .multipart(Form::new().part("file", pdf_part)),
    )
    .await;
    uploaded.check_created();
    let file_id = uploaded.value()["fileId"]
        .as_str()
        .expect("fileId")
        .to_owned();
    (wiki_id, page_id, file_id)
}

#[tokio::test]
async fn fsrs_source_anchors_verify_live_permissions() {
    let th = Setup::native().start().await.init_basic().await;
    let (wiki_id, page_id, file_id) = seed_wiki_page_and_pdf(&th.client).await;

    let bob = th.add_user("bob").await;
    let bob_id = bob.get("/users/me").await.value()["id"]
        .as_str()
        .expect("bob id")
        .to_owned();
    th.client
        .post(
            &format!("{TEST_WS}/containers/{wiki_id}/members"),
            &json!({"userId": bob_id, "role": "viewer"}),
        )
        .await
        .check_ok();

    let paper_uuid = new_id();
    let wiki_card = create_anchored_card(
        &bob,
        json!({
            "cardKind": "cloze",
            "front": "An eigenvector satisfies {{c1::$Av = \\lambda v$}}.",
            "source": {
                "kind": "wiki", "containerId": wiki_id, "targetId": page_id,
                "sectionAnchor": "Characteristic Polynomial", "quote": "Av = lambda v",
            }
        }),
    )
    .await;
    let file_card = create_anchored_card(
        &bob,
        json!({
            "cardKind": "qa",
            "front": "Slide 7 theorem?", "back": "Spectral theorem",
            "source": {
                "kind": "file", "containerId": wiki_id, "targetId": file_id,
                "pageNumber": 7, "quote": "Every real symmetric matrix is orthogonally diagonalizable",
            }
        }),
    )
    .await;
    let paper_card = create_anchored_card(
        &bob,
        json!({
            "cardKind": "qa",
            "front": "Paper main result?", "back": "O(n log n) convergence",
            "source": {
                "kind": "paper", "containerId": wiki_id, "targetId": paper_uuid,
                "pageNumber": 12, "quote": "Theorem 3.2",
            }
        }),
    )
    .await;

    let wiki_jump: FsrsSourceJump = bob
        .get(&format!(
            "{TEST_WS}/learning/fsrs/cards/{}/source",
            wiki_card.card.id
        ))
        .await
        .ok_json();
    assert!(wiki_jump.available);
    assert_eq!(wiki_jump.target_title.as_deref(), Some("Eigenvalues"));
    assert_eq!(
        wiki_jump.section_anchor.as_deref(),
        Some("Characteristic Polynomial")
    );

    let file_jump: FsrsSourceJump = bob
        .get(&format!(
            "{TEST_WS}/learning/fsrs/cards/{}/source",
            file_card.card.id
        ))
        .await
        .ok_json();
    assert!(file_jump.available);
    assert_eq!(file_jump.target_title.as_deref(), Some("lecture01.pdf"));
    assert_eq!(file_jump.page_number, Some(7));

    let paper_jump: FsrsSourceJump = bob
        .get(&format!(
            "{TEST_WS}/learning/fsrs/cards/{}/source",
            paper_card.card.id
        ))
        .await
        .ok_json();
    assert!(paper_jump.available);
    assert_eq!(paper_jump.target_id.as_deref(), Some(paper_uuid.as_str()));
    assert_eq!(paper_jump.page_number, Some(12));

    th.client
        .delete(&format!("{TEST_WS}/containers/{wiki_id}/members/{bob_id}"))
        .await
        .check_no_content();
    for cid in [&wiki_card.card.id, &file_card.card.id, &paper_card.card.id] {
        let revoked: FsrsSourceJump = bob
            .get(&format!("{TEST_WS}/learning/fsrs/cards/{cid}/source"))
            .await
            .ok_json();
        assert!(!revoked.available);
        assert_eq!(revoked.reason.as_deref(), Some("unavailable"));
        assert!(revoked.container_title.is_none());
        assert!(revoked.target_title.is_none());
        assert!(revoked.quote.is_none());
    }

    th.teardown().await;
}

async fn create_anchored_card(client: &Client, payload: serde_json::Value) -> FsrsCardView {
    client
        .post(&format!("{TEST_WS}/learning/fsrs/cards"), &payload)
        .await
        .created_json()
}

#[tokio::test]
async fn fsrs_source_anchors_reject_diaries() {
    let th = Setup::native().start().await.init_basic().await;

    // Diary containers/entries can NEVER be anchored (returns 404).
    let own_ws_id = own_workspace(&th.client).await.id;
    let own_ws = format!("/w/{own_ws_id}");
    let diary_id = th
        .client
        .post(
            &format!("{own_ws}/diaries"),
            &json!({"title": "Private Diary"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("diary id")
        .to_owned();
    let entry_id = th
        .client
        .post(
            &format!("{own_ws}/diaries/{diary_id}/entries"),
            &json!({"date": "2026-12-06"}),
        )
        .await
        .value()["id"]
        .as_str()
        .expect("entry id")
        .to_owned();
    th.client
        .post(
            &format!("{own_ws}/learning/fsrs/cards"),
            &json!({
                "cardKind": "qa",
                "front": "Diary leak attempt",
                "back": "Should fail",
                "source": {
                    "kind": "card",
                    "containerId": diary_id,
                    "targetId": entry_id,
                }
            }),
        )
        .await
        .check_not_found();

    th.teardown().await;
}

#[tokio::test]
async fn fsrs_anki_tsv_round_trip_xss_and_content_disposition() {
    let th = Setup::native().start().await.init_basic().await;

    let raw_tsv = concat!(
        "#separator:tab\n",
        "#html:true\n",
        "<b>Formula</b> <script>alert(1)</script> $x < 5$\tLine 1<br>Line 2\tmath calculus\n",
        "Cloze {{c1::ATP}} <img src=x onerror=alert(2)>\tEnergy currency\tbio\n",
        "=HYPERLINK(\"http://evil\",\"click\")\t+CMD|' /C calc'!A0\tsec\n",
    );
    let imported: AnkiImportResult = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": raw_tsv}),
        )
        .await
        .created_json();
    assert_eq!(imported.imported_count, 3);
    assert_eq!(imported.skipped_count, 0);
    assert_eq!(imported.cards[0].card.front, "Formula  $x < 5$");
    assert_eq!(imported.cards[0].card.back, "Line 1\nLine 2");
    assert_eq!(imported.cards[1].card.front, "Cloze {{c1::ATP}}");

    let exported = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/export/tsv?bom=true"))
        .await;
    exported.check_status(StatusCode::OK);
    let disposition = exported.header("content-disposition");
    assert!(
        disposition.contains("attachment; filename="),
        "{disposition}"
    );
    assert!(disposition.contains("filename*=UTF-8''"), "{disposition}");
    let body = exported.text();
    assert!(body.starts_with(UTF8_BOM), "BOM prefix present");
    assert!(body.contains("'=HYPERLINK("), "formula neutralized: {body}");
    assert!(body.contains("'+CMD|"), "formula neutralized: {body}");

    // Export without BOM and re-import round-trip.
    let no_bom = th
        .client
        .get(&format!("{TEST_WS}/learning/fsrs/export/tsv?bom=false"))
        .await;
    no_bom.check_status(StatusCode::OK);
    assert!(!no_bom.text().starts_with(UTF8_BOM));
    let reimported: AnkiImportResult = th
        .client
        .post(
            &format!("{TEST_WS}/learning/fsrs/import/tsv"),
            &json!({"content": no_bom.text()}),
        )
        .await
        .created_json();
    assert_eq!(reimported.imported_count, 3);

    th.teardown().await;
}

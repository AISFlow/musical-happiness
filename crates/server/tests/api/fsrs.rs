//! End-to-end API integration tests for personal FSRS flashcards:
//! - Cloze & Q/A CRUD, deterministic FSRS-5 review scheduling, next-interval previews
//! - `can_use_fsrs` entitlement gate (`403 plan_limit`, downgrade readability/exportability)
//! - Source anchors (`wiki`, `card`, `unit`, `file` with `pageNumber`, forward-compatible `paper`)
//!   with live read-permission re-verification on jump and zero `Diary` access
//! - Bounded Anki `.tsv` export/import round-trip, XSS/formula sanitization, `Content-Disposition`
//! - Strict per-user isolation

mod tsv_and_cloze;

use fvoci_model::fsrs::{FsrsCardList, FsrsCardView, FsrsSourceJump, ReviewedFsrsCard};
use fvoci_model::new_id;
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::json;

use crate::common::{Client, Setup};
use crate::own_space::own_workspace;
use crate::plans::{on as entitlements_on, set_plan};
use crate::steps::Steps;

/// The card the last of `asked` answers with.
async fn card(steps: &mut Steps, asked: &str) -> FsrsCardView {
    steps.run(asked).await.json()
}

/// The cards the last of `asked` answers with.
async fn cards(steps: &mut Steps, asked: &str) -> FsrsCardList {
    steps.run(asked).await.json()
}

#[tokio::test]
async fn fsrs_cloze_qa_crud_review_and_interval_previews() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let gauss = json!({
        "cardKind": "cloze",
        "front": "The Gaussian integral is {{c1::$\\int_{-\\infty}^{\\infty} e^{-x^2}\\,dx = \\sqrt{\\pi}$}}.",
        "back": "Polar coordinates proof",
        "clozeIndex": 1,
        "tags": ["math", "calculus"],
    });
    steps.name("gauss", gauss.to_string());
    let made = "POST {ws}/learning/fsrs/cards {gauss} => 201 | card=/id";
    let made = card(&mut steps, made).await;
    assert_eq!(made.card.reps, 0);
    let next = &made.next_intervals;
    assert!(next.again.interval_seconds < next.hard.interval_seconds);
    assert!(next.hard.interval_seconds < next.good.interval_seconds);
    assert!(next.good.interval_seconds < next.easy.interval_seconds);

    let reviewed = r#"
# Invalid cloze (no {{...}} deletion) is refused with 400.
POST {ws}/learning/fsrs/cards {"cardKind": "cloze", "front": "No cloze markers here"} => 400
# Review with Good -> advances state, persists log, recomputes previews.
POST {ws}/learning/fsrs/cards/{card}/review {"rating": "good"} => 200"#;
    let outcome: ReviewedFsrsCard = steps.run(reviewed).await.json();
    assert_eq!(outcome.card.card.reps, 1);
    assert_eq!(outcome.log.card_id, made.card.id);
    assert!(outcome.card.card.due_at > made.card.due_at);

    // Patch tags and verify list filtering.
    let patched = r#"PATCH {ws}/learning/fsrs/cards/{card} {"tags": ["math", "integral"]}
    => 200"#;
    let patched = card(&mut steps, patched).await;
    assert_eq!(patched.card.tags, vec!["math", "integral"]);
    let listed = "GET {ws}/learning/fsrs/cards?tag=integral => 200";
    let listed = cards(&mut steps, listed).await;
    assert_eq!(listed.cards.len(), 1);
    assert_eq!(listed.total_count, 1);
    assert!(listed.can_use_fsrs);

    // Second user in same workspace cannot view, review, or delete user 1's card.
    steps.person("bob", &th.add_user("bob").await);
    let bob_list = "bob: GET {ws}/learning/fsrs/cards => 200";
    let bob_list = cards(&mut steps, bob_list).await;
    assert!(bob_list.cards.is_empty() && bob_list.total_count == 0);
    let asked = r#"
bob: POST {ws}/learning/fsrs/cards/{card}/review {"rating": "good"} => 404
bob: DELETE {ws}/learning/fsrs/cards/{card} => 404
DELETE {ws}/learning/fsrs/cards/{card} => 204"#;
    steps.run(asked).await;
    th.teardown().await;
}

#[tokio::test]
async fn fsrs_can_use_fsrs_entitlement_gate_and_downgrade_portability() {
    let setup = Setup::native().configure(entitlements_on);
    let th = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let limit = r#"{"reason": "plan_limit", "capability": "can_use_fsrs"}"#;
    steps.name("limit", limit);

    let free = r#"
# Default Free tier blocks card creation and TSV import with 403 plan_limit.
POST {ws}/learning/fsrs/cards {"cardKind": "qa", "front": "Q", "back": "A"} => 403 | has {limit}
POST {ws}/learning/fsrs/import/tsv {"content": "Front\tBack\n"} => 403 | has {limit}
# Empty TSV body must still hit 403 plan_limit before parsing (no empty-TSV bypass).
POST {ws}/learning/fsrs/import/tsv {"content": ""} => 403 | has {limit}
GET {ws}/learning/fsrs/cards => 200"#;
    let list_free = cards(&mut steps, free).await;
    assert!(!list_free.can_use_fsrs);

    // Upgrade to Edu -> creation & review succeed.
    set_plan(&th, "tier", "'edu'").await;
    let made = r#"POST {ws}/learning/fsrs/cards {"cardKind": "qa", "front": "Q1", "back": "A1"}
    => 201 | card=/id"#;
    card(&mut steps, made).await;

    // Downgrade back to Free -> review/patch blocked with 403 plan_limit, while read,
    // export, and delete remain available.
    set_plan(&th, "tier", "'free'").await;
    let downgraded = r#"
POST {ws}/learning/fsrs/cards/{card}/review {"rating": "good"} => 403 | has {limit}
GET {ws}/learning/fsrs/cards => 200"#;
    let list_after = cards(&mut steps, downgraded).await;
    assert_eq!(list_after.cards.len(), 1);
    assert!(!list_after.can_use_fsrs);

    let export_resp = steps.run("GET {ws}/learning/fsrs/export/tsv => 200").await;
    assert!(export_resp.text().contains("Q1\tA1"));
    let deleted = "DELETE {ws}/learning/fsrs/cards/{card} => 204";
    steps.run(deleted).await;
    th.teardown().await;
}

/// Names `{wiki}`, a private wiki, `{page}`, a page of it, and `{file}`, a PDF in it.
async fn seed_wiki_page_and_pdf(steps: &mut Steps) {
    let seeded = r#"
POST {ws}/wikis {"visibility": "private", "title": "Linear Algebra Wiki"} => 201 | wiki=/id
POST {ws}/wikis/{wiki}/pages {"title": "Eigenvalues"} => 201 | page=/id"#;
    steps.run(seeded).await;
    let pdf_part = Part::bytes(b"%PDF-1.4\n%test\n".to_vec()).file_name("lecture01.pdf");
    let files = steps.filled("{ws}/containers/{wiki}/files");
    let upload = steps.client("").request(Method::POST, &files);
    let upload = upload.multipart(Form::new().part("file", pdf_part));
    let uploaded = Client::send(upload).await;
    uploaded.check_created();
    let file_id = uploaded.value()["fileId"].clone();
    steps.name("file", file_id.as_str().expect("fileId"));
}

/// Where the card `card_id` came from, as `bob` is told.
async fn jump(steps: &Steps, card_id: &str) -> FsrsSourceJump {
    let source = format!("bob: GET {{ws}}/learning/fsrs/cards/{card_id}/source");
    steps.ask(&source).await.ok_json()
}

#[tokio::test]
async fn fsrs_source_anchors_verify_live_permissions() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    seed_wiki_page_and_pdf(&mut steps).await;

    steps.person("bob", &th.add_user("bob").await);
    let shared = r#"
bob: GET /users/me => 200 | bob-id=/id
POST {ws}/containers/{wiki}/members {"userId": "{bob-id}", "role": "viewer"} => 200"#;
    steps.run(shared).await;

    let paper_uuid = new_id();
    steps.name("paper", &paper_uuid);
    let eigen = json!({
        "cardKind": "cloze",
        "front": "An eigenvector satisfies {{c1::$Av = \\lambda v$}}.",
        "source": {
            "kind": "wiki", "containerId": steps.named("wiki"), "targetId": steps.named("page"),
            "sectionAnchor": "Characteristic Polynomial", "quote": "Av = lambda v",
        }
    });
    steps.name("eigen", eigen.to_string());
    let wiki_card = "bob: POST {ws}/learning/fsrs/cards {eigen} => 201";
    let wiki_card = card(&mut steps, wiki_card).await;
    let file_card = r#"bob: POST {ws}/learning/fsrs/cards {"cardKind": "qa",
    "front": "Slide 7 theorem?", "back": "Spectral theorem", "source": {"kind": "file",
    "containerId": "{wiki}", "targetId": "{file}", "pageNumber": 7,
    "quote": "Every real symmetric matrix is orthogonally diagonalizable"}} => 201"#;
    let file_card = card(&mut steps, file_card).await;
    let paper_card = r#"bob: POST {ws}/learning/fsrs/cards {"cardKind": "qa",
    "front": "Paper main result?", "back": "O(n log n) convergence", "source": {"kind": "paper",
    "containerId": "{wiki}", "targetId": "{paper}", "pageNumber": 12, "quote": "Theorem 3.2"}}
    => 201"#;
    let paper_card = card(&mut steps, paper_card).await;

    let wiki_jump = jump(&steps, &wiki_card.card.id).await;
    assert!(wiki_jump.available);
    assert_eq!(wiki_jump.target_title.as_deref(), Some("Eigenvalues"));
    let anchor = wiki_jump.section_anchor.as_deref();
    assert_eq!(anchor, Some("Characteristic Polynomial"));

    let file_jump = jump(&steps, &file_card.card.id).await;
    assert!(file_jump.available);
    assert_eq!(file_jump.target_title.as_deref(), Some("lecture01.pdf"));
    assert_eq!(file_jump.page_number, Some(7));

    let paper_jump = jump(&steps, &paper_card.card.id).await;
    assert!(paper_jump.available);
    assert_eq!(paper_jump.target_id.as_deref(), Some(paper_uuid.as_str()));
    assert_eq!(paper_jump.page_number, Some(12));

    let removed = "DELETE {ws}/containers/{wiki}/members/{bob-id} => 204";
    steps.run(removed).await;
    for cid in [&wiki_card.card.id, &file_card.card.id, &paper_card.card.id] {
        let revoked = jump(&steps, cid).await;
        assert!(!revoked.available);
        assert_eq!(revoked.reason.as_deref(), Some("unavailable"));
        assert!(revoked.container_title.is_none());
        assert!(revoked.target_title.is_none());
        assert!(revoked.quote.is_none());
    }

    th.teardown().await;
}

#[tokio::test]
async fn fsrs_source_anchors_reject_diaries() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let own_ws_id = own_workspace(&th.client).await.id;
    steps.name("own", format!("/w/{own_ws_id}"));

    // Diary containers/entries can NEVER be anchored (returns 404).
    let asked = r#"
POST {own}/diaries {"title": "Private Diary"} => 201 | diary=/id
POST {own}/diaries/{diary}/entries {"date": "2026-12-06"} => 201 | entry=/id
POST {own}/learning/fsrs/cards {"cardKind": "qa", "front": "Diary leak attempt",
    "back": "Should fail", "source": {"kind": "card", "containerId": "{diary}",
    "targetId": "{entry}"}} => 404"#;
    steps.run(asked).await;

    th.teardown().await;
}

//! Integration tests for board DB AI property autofill
//! (`POST /api/v1/w/{workspaceId}/boards/{boardId}/ai-autofill`).

use std::time::{Duration, Instant};

use fvoci_model::ai::{BoardAiAutofillResult, BoardAiAutofillStatus, BoardAiAutofillValue};
use fvoci_model::new_id;
use fvoci_server::config::ai::AiSettings;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::ai::{ORG_KEY, server_with, set};
use crate::common::{ApiResponse, Client, ROOT_WS, UNKNOWN_ID};
use crate::fake_anthropic::{ANSWERING_MODEL, FakeAnthropic};

fn id_of(value: &Value) -> String {
    value["id"].as_str().expect("an id").to_owned()
}

fn problem_shape(resp: &ApiResponse) -> Value {
    let body: Value = serde_json::from_str(&resp.text()).expect("problem json");
    json!({
        "type": body["type"],
        "title": body["title"],
        "status": body["status"],
        "detail": body["detail"],
    })
}

fn body_of(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

async fn autofill(client: &Client, ws: &str, board_id: &str, payload: &Value) -> ApiResponse {
    client
        .post(&format!("{ws}/boards/{board_id}/ai-autofill"), payload)
        .await
}

async fn create_autofill_board(client: &Client, ws: &str, visibility: &str) -> String {
    let board: Value = client
        .post(
            &format!("{ws}/boards"),
            &json!({
                "title": "스프린트 보드",
                "visibility": visibility,
                "cardProperties": [
                    {"id": "prop-summary", "name": "요약", "type": "text"},
                    {
                        "id": "prop-tags",
                        "name": "핵심 태그",
                        "type": "multiSelect",
                        "options": [
                            {"id": "opt-backend", "label": "백엔드", "color": "blue"},
                            {"id": "opt-urgent", "label": "긴급", "color": "red"},
                            {"id": "opt-security", "label": "보안", "color": "green"},
                        ]
                    },
                    {"id": "prop-empty-multi", "name": "빈 태그", "type": "multiSelect", "options": []},
                    {"id": "prop-date", "name": "마감일", "type": "date"},
                    {"id": "prop-num", "name": "점수", "type": "number"},
                ],
            }),
        )
        .await
        .created_json();
    id_of(&board)
}

async fn create_card(
    client: &Client,
    ws: &str,
    board_id: &str,
    title: &str,
    body_markdown: &str,
) -> String {
    let card: Value = client
        .post(
            &format!("{ws}/boards/{board_id}/cards"),
            &json!({"title": title, "bodyMarkdown": body_markdown}),
        )
        .await
        .created_json();
    id_of(&card)
}

#[tokio::test]
async fn autofill_writes_text_and_multiselect_atomically_from_body_and_comments() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("인증 모듈 PostgreSQL 마이그레이션 완료 후 배포 예정입니다.");
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true, "apiKey": ORG_KEY})).await;

    let board_id = create_autofill_board(admin, ROOT_WS, "private").await;
    let card1 = create_card(
        admin,
        ROOT_WS,
        &board_id,
        "인증 리팩토링",
        "세션 쿠키 저장소를 PostgreSQL로 이전합니다.",
    )
    .await;
    let card2 = create_card(
        admin,
        ROOT_WS,
        &board_id,
        "감사 로그 정리",
        "조직 경계 감사 항목을 점검합니다.",
    )
    .await;

    // Add a recent comment on card1 and prove it is passed inside the fenced prompt.
    admin
        .post(
            &format!("{ROOT_WS}/boards/{board_id}/cards/{card1}/comments"),
            &json!({"body": body_of("금요일 전까지 보안 리뷰 완료 필요")}),
        )
        .await
        .check_status(StatusCode::CREATED);

    let text_res: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({
            "cardIds": [card1, card2],
            "propertyId": "prop-summary",
            "preset": "summary",
        }),
    )
    .await
    .ok_json();
    assert_eq!(text_res.property_id, "prop-summary");
    assert_eq!(text_res.model, ANSWERING_MODEL);
    assert_eq!(text_res.provider, "anthropic");
    assert_eq!(text_res.items.len(), 2);
    assert_eq!(text_res.items[0].status, BoardAiAutofillStatus::Updated);
    assert_eq!(text_res.items[1].status, BoardAiAutofillStatus::Updated);

    let requests = fake.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        requests
            .iter()
            .all(|request| request.api_key.as_deref() == Some(ORG_KEY))
    );
    // The cards are asked at once: which request came first is not said.
    let first_user = requests
        .iter()
        .filter_map(|request| request.body["messages"][0]["content"].as_str())
        .find(|content| content.contains("세션 쿠키 저장소"))
        .expect("card1's body in a prompt");
    assert!(
        first_user.contains("금요일 전까지 보안 리뷰"),
        "comment in prompt"
    );
    assert!(first_user.contains("<comments-"), "comments fenced");

    // Verify atomic DB persistence on both cards.
    let saved1: Value = admin
        .get(&format!("{ROOT_WS}/cards/{card1}"))
        .await
        .ok_json();
    assert_eq!(
        saved1["properties"]["prop-summary"],
        "인증 모듈 PostgreSQL 마이그레이션 완료 후 배포 예정입니다."
    );
    let saved2: Value = admin
        .get(&format!("{ROOT_WS}/cards/{card2}"))
        .await
        .ok_json();
    assert_eq!(
        saved2["properties"]["prop-summary"],
        "인증 모듈 PostgreSQL 마이그레이션 완료 후 배포 예정입니다."
    );

    // MultiSelect autofill maps labels to option IDs and drops hallucinated tags.
    verify_multiselect_and_custom_autofill(&fake, admin, &board_id, &card1).await;

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// One autofill is bounded as a whole and in each answer: each card's request asks for
/// no more tokens than its property's value takes, the cards are asked a few at a time
/// within one deadline, and a card not answered by then is reported `timed_out` with
/// nothing written to it, while the cards that were answered are written together.
#[tokio::test]
async fn autofill_bounds_each_answer_and_the_run_and_writes_the_cards_that_finished() {
    const STALLS: &str = "STALLING_CARD_MARKER_7731";
    let fake = FakeAnthropic::start().await;
    fake.set_answer("짧은 요약입니다.");
    let settings = AiSettings {
        autofill_deadline: Duration::from_secs(3),
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;

    let board_id = create_autofill_board(admin, ROOT_WS, "private").await;
    let first = create_card(admin, ROOT_WS, &board_id, "첫 카드", "평범한 내용").await;
    let stalled = create_card(admin, ROOT_WS, &board_id, "멈추는 카드", STALLS).await;
    let last = create_card(admin, ROOT_WS, &board_id, "셋째 카드", "다른 내용").await;
    fake.stall_when_asked(STALLS);

    let begun = Instant::now();
    let result: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [first, stalled, last], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await
    .ok_json();
    let took = begun.elapsed();
    assert!(
        took < Duration::from_secs(30),
        "answered by the deadline, not after the provider's minute of silence: {took:?}"
    );
    let statuses: Vec<_> = result
        .items
        .iter()
        .map(|item| (item.card_id.as_str(), item.status, item.reason.as_deref()))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (first.as_str(), BoardAiAutofillStatus::Updated, None),
            (
                stalled.as_str(),
                BoardAiAutofillStatus::Failed,
                Some("timed_out")
            ),
            (last.as_str(), BoardAiAutofillStatus::Updated, None),
        ]
    );
    for (card, written) in [
        (&first, json!("짧은 요약입니다.")),
        (&stalled, Value::Null),
        (&last, json!("짧은 요약입니다.")),
    ] {
        let saved: Value = admin
            .get(&format!("{ROOT_WS}/cards/{card}"))
            .await
            .ok_json();
        assert_eq!(saved["properties"]["prop-summary"], written, "{card}");
    }
    let budgets: Vec<u64> = fake
        .requests()
        .iter()
        .filter(|request| request.path == "/v1/messages")
        .map(|request| request.body["max_tokens"].as_u64().expect("max_tokens"))
        .collect();
    assert_eq!(budgets.len(), 3, "each card asked once");
    assert!(
        budgets.iter().all(|budget| (1..=2_048).contains(budget)),
        "a text value's budget, not the assistant's 16,384: {budgets:?}"
    );

    // A choice of options is a few short labels: a far smaller budget.
    fake.set_answer("- 백엔드");
    let tags: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [first], "propertyId": "prop-tags", "preset": "keywords"}),
    )
    .await
    .ok_json();
    assert_eq!(tags.items[0].status, BoardAiAutofillStatus::Updated);
    let tags_budget = fake.last().body["max_tokens"].as_u64().expect("max_tokens");
    assert!((1..=256).contains(&tags_budget), "{tags_budget}");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// How many messages the fake was asked for.
fn messages(fake: &FakeAnthropic) -> usize {
    fake.requests()
        .iter()
        .filter(|request| request.path == "/v1/messages")
        .count()
}

/// A request given up while its cards are being answered (the dialog's Stop, a closed
/// dialog or tab) is given up on the server too: nothing is written, not even what is
/// answered after it, no card is begun after it, and a card not begun takes no turn of
/// the hour.
#[tokio::test]
async fn a_request_given_up_mid_run_writes_nothing_and_spends_no_turn_on_cards_not_begun() {
    const SLOW: &str = "SLOW_CARD_MARKER_4412";
    let fake = FakeAnthropic::start().await;
    fake.set_answer("늦게 온 요약입니다.");
    let settings = AiSettings {
        ai_requests_per_user_hour: 6,
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let board_id = create_autofill_board(admin, ROOT_WS, "private").await;
    let mut cards = Vec::new();
    for n in 0..4 {
        cards.push(create_card(admin, ROOT_WS, &board_id, &format!("느린 카드 {n}"), SLOW).await);
    }
    for n in 0..2 {
        let title = format!("빠른 카드 {n}");
        cards.push(create_card(admin, ROOT_WS, &board_id, &title, "보통 내용").await);
    }
    // The first four are begun at once and answered late; the last two wait for them.
    fake.answer_slowly_when_asked(SLOW, Duration::from_millis(1_500));

    let run = json!({"cardIds": cards, "propertyId": "prop-summary", "preset": "summary"});
    tokio::select! {
        resp = autofill(admin, ROOT_WS, &board_id, &run) => {
            panic!("answered before it was given up: {}", resp.text());
        }
        () = async {
            while messages(&fake) < 4 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        } => {}
    }
    // Past the late answers, and past what a run that went on would have written.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        messages(&fake),
        4,
        "no card was begun after the request was given up"
    );
    for card in &cards {
        let saved: Value = admin
            .get(&format!("{ROOT_WS}/cards/{card}"))
            .await
            .ok_json();
        assert_eq!(saved["properties"]["prop-summary"], Value::Null, "{card}");
    }

    // The four cards begun took four turns of six: two are left, for the next run.
    let next: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [cards[4], cards[5], cards[0]], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await
    .ok_json();
    let statuses: Vec<_> = next
        .items
        .iter()
        .map(|item| (item.status, item.reason.as_deref()))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (BoardAiAutofillStatus::Updated, None),
            (BoardAiAutofillStatus::Updated, None),
            (BoardAiAutofillStatus::Failed, Some("ai_rate_limited")),
        ]
    );
    ts.stop().await.expect("the server stops");
    fake.stop();
}

async fn verify_multiselect_and_custom_autofill(
    fake: &FakeAnthropic,
    admin: &Client,
    board_id: &str,
    card1: &str,
) {
    fake.set_answer("- 백엔드\n- 긴급\n- 존재하지않는태그");
    let tags_res: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        board_id,
        &json!({
            "cardIds": [card1],
            "propertyId": "prop-tags",
            "preset": "keywords",
        }),
    )
    .await
    .ok_json();
    assert_eq!(
        tags_res.items[0].status,
        BoardAiAutofillStatus::Updated,
        "multiSelect autofill should update card"
    );
    assert_eq!(
        tags_res.items[0].value,
        Some(BoardAiAutofillValue::Options(vec![
            "opt-backend".to_owned(),
            "opt-urgent".to_owned(),
        ])),
        "hallucinated tag labels must be filtered out"
    );
    let saved1_after: Value = admin
        .get(&format!("{ROOT_WS}/cards/{card1}"))
        .await
        .ok_json();
    assert_eq!(
        saved1_after["properties"]["prop-tags"],
        json!(["opt-backend", "opt-urgent"]),
        "matched option IDs must persist on the card"
    );

    fake.set_answer("1. 보안 리뷰 완료");
    let custom_res: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        board_id,
        &json!({
            "cardIds": [card1],
            "propertyId": "prop-summary",
            "preset": "custom",
            "customInstruction": "가장 급한 할 일 한 줄로 적어줘",
        }),
    )
    .await
    .ok_json();
    assert_eq!(
        custom_res.items[0].status,
        BoardAiAutofillStatus::Updated,
        "custom preset should update card"
    );
    let custom_prompt = fake.last().body["messages"][0]["content"]
        .as_str()
        .expect("prompt")
        .to_owned();
    assert!(
        custom_prompt.contains("<instruction-"),
        "custom instruction must be wrapped in a cryptographic fence"
    );
    assert!(
        custom_prompt.contains("가장 급한 할 일 한 줄로 적어줘"),
        "custom instruction text must be forwarded to the provider"
    );
}

#[tokio::test]
async fn autofill_enforces_edit_permissions_refuses_diary_and_preserves_visibility_uniformity() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let (owner, member) = (&ts.client, &ts.client2);
    let member_id = member.me().await.id;
    set(owner, &org_id, &json!({"enabled": true})).await;

    let priv_board = create_autofill_board(owner, ROOT_WS, "private").await;
    let priv_card = create_card(owner, ROOT_WS, &priv_board, "비밀 작업", "내부 본문").await;
    let other_board = create_autofill_board(owner, ROOT_WS, "open").await;
    let other_card = create_card(owner, ROOT_WS, &other_board, "다른 보드 카드", "본문").await;
    let wiki: Value = owner
        .post(
            &format!("{ROOT_WS}/wikis"),
            &json!({"title": "위키", "visibility": "open"}),
        )
        .await
        .created_json();
    let wiki_id = id_of(&wiki);

    // Personal diary setup.
    let own = crate::own_space::own_workspace(owner).await;
    let own_ws = format!("/w/{}", own.id);
    let diary_path = crate::diaries::a_diary(owner, &own_ws).await;
    let diary_id = crate::diaries::last_of(&diary_path).to_owned();
    let own_board = create_autofill_board(owner, &own_ws, "private").await;
    let own_card = create_card(owner, &own_ws, &own_board, "개인 카드", "개인 내용").await;

    let payload = json!({
        "cardIds": [priv_card],
        "propertyId": "prop-summary",
        "preset": "summary",
    });

    // Uniform 404 across hidden private board, wiki, diary, missing UUID, and malformed boardId.
    let missing_resp = autofill(member, ROOT_WS, UNKNOWN_ID, &payload).await;
    missing_resp.check_status(StatusCode::NOT_FOUND);
    for target in [&priv_board, &wiki_id, &diary_id, "no-board"] {
        let resp = autofill(member, ROOT_WS, target, &payload).await;
        resp.check_status(StatusCode::NOT_FOUND);
        assert_eq!(
            problem_shape(&resp),
            problem_shape(&missing_resp),
            "uniform 404 for {target}"
        );
    }

    // Viewer & Commenter get 403; Editor gets uniform 404 for unknown/malformed/other-board cards.
    verify_board_role_and_card_uniformity(
        owner,
        member,
        &member_id,
        &priv_board,
        &other_card,
        &payload,
    )
    .await;

    // Personal-space board is refused with 403 ai_disabled, and diary in own space is 404.
    let own_refused = autofill(
        owner,
        &own_ws,
        &own_board,
        &json!({"cardIds": [own_card], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await;
    own_refused.check_status(StatusCode::FORBIDDEN);
    assert_eq!(own_refused.error_reason(), "ai_disabled");
    autofill(owner, &own_ws, &diary_id, &payload)
        .await
        .check_status(StatusCode::NOT_FOUND);

    // Guest of the workspace gets 404.
    let guest = ts.add_user("autofill-guest").await;
    let guest_id = guest.me().await.id;
    owner
        .put(
            &format!("{ROOT_WS}/members/{guest_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();
    autofill(&guest, ROOT_WS, &other_board, &payload)
        .await
        .check_status(StatusCode::NOT_FOUND);

    assert_eq!(
        fake.count(),
        0,
        "No refused request may ever contact the AI provider"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

async fn verify_board_role_and_card_uniformity(
    owner: &Client,
    member: &Client,
    member_id: &str,
    priv_board: &str,
    other_card: &str,
    payload: &Value,
) {
    owner
        .post(
            &format!("{ROOT_WS}/containers/{priv_board}/members"),
            &json!({"userId": member_id, "role": "viewer"}),
        )
        .await
        .check_ok();
    autofill(member, ROOT_WS, priv_board, payload)
        .await
        .check_status(StatusCode::FORBIDDEN);
    owner
        .put(
            &format!("{ROOT_WS}/containers/{priv_board}/members/{member_id}"),
            &json!({"role": "commenter"}),
        )
        .await
        .check_ok();
    autofill(member, ROOT_WS, priv_board, payload)
        .await
        .check_status(StatusCode::FORBIDDEN);
    owner
        .put(
            &format!("{ROOT_WS}/containers/{priv_board}/members/{member_id}"),
            &json!({"role": "editor"}),
        )
        .await
        .check_ok();
    let unknown_card_resp = autofill(
        member,
        ROOT_WS,
        priv_board,
        &json!({"cardIds": [UNKNOWN_ID], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await;
    unknown_card_resp.check_status(StatusCode::NOT_FOUND);
    for bad_card in ["not-a-uuid", other_card] {
        let resp = autofill(
            member,
            ROOT_WS,
            priv_board,
            &json!({"cardIds": [bad_card], "propertyId": "prop-summary", "preset": "summary"}),
        )
        .await;
        resp.check_status(StatusCode::NOT_FOUND);
        assert_eq!(
            problem_shape(&resp),
            problem_shape(&unknown_card_resp),
            "uniform card 404 for {bad_card}"
        );
    }
}

#[tokio::test]
async fn autofill_validates_bounds_property_types_empty_cards_and_rate_limits() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 1,
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;

    let board_id = create_autofill_board(admin, ROOT_WS, "private").await;
    let card1 = create_card(admin, ROOT_WS, &board_id, "첫 번째 카드", "첫 번째 내용").await;
    let card2 = create_card(admin, ROOT_WS, &board_id, "두 번째 카드", "두 번째 내용").await;
    let empty_card = create_card(admin, ROOT_WS, &board_id, "", "").await;

    // 0 cards, > 20 cards, duplicates, bad property types, and custom bounds -> 400.
    verify_invalid_autofill_requests(admin, &board_id, &card1).await;

    // Empty card is skipped without calling provider or consuming rate limit.
    let skipped: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [empty_card], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await
    .ok_json();
    assert_eq!(skipped.items[0].status, BoardAiAutofillStatus::Skipped);
    assert_eq!(skipped.items[0].reason.as_deref(), Some("empty_card"));
    assert_eq!(fake.count(), 0);

    // Mid-batch rate limit: card1 updates atomically, card2 reports failed(ai_rate_limited).
    let partial: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [card1, card2], "propertyId": "prop-summary", "preset": "action_items"}),
    )
    .await
    .ok_json();
    assert_eq!(partial.items[0].status, BoardAiAutofillStatus::Updated);
    assert_eq!(partial.items[1].status, BoardAiAutofillStatus::Failed);
    assert_eq!(partial.items[1].reason.as_deref(), Some("ai_rate_limited"));
    assert_eq!(fake.count(), 1);

    // Next request immediately returns 429 ai_rate_limited.
    let limited = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [card2], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await;
    limited.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(limited.error_reason(), "ai_rate_limited");
    assert_eq!(fake.count(), 1);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

async fn verify_invalid_autofill_requests(admin: &Client, board_id: &str, card1: &str) {
    let twenty_one: Vec<String> = (0..21).map(|_| fvoci_model::new_id()).collect();
    let invalid_payloads = [
        json!({"cardIds": [], "propertyId": "prop-summary", "preset": "summary"}),
        json!({"cardIds": twenty_one, "propertyId": "prop-summary", "preset": "summary"}),
        json!({"cardIds": [card1, card1], "propertyId": "prop-summary", "preset": "summary"}),
        json!({"cardIds": [card1], "propertyId": "prop-date", "preset": "summary"}),
        json!({"cardIds": [card1], "propertyId": "prop-num", "preset": "summary"}),
        json!({"cardIds": [card1], "propertyId": "prop-empty-multi", "preset": "summary"}),
        json!({"cardIds": [card1], "propertyId": "prop-missing", "preset": "summary"}),
        json!({"cardIds": [card1], "propertyId": "prop-summary", "preset": "custom"}),
        json!({
            "cardIds": [card1],
            "propertyId": "prop-summary",
            "preset": "custom",
            "customInstruction": "가".repeat(301),
        }),
    ];
    for payload in invalid_payloads {
        autofill(admin, ROOT_WS, board_id, &payload)
            .await
            .check_status(StatusCode::BAD_REQUEST);
    }
}

/// Autofill writes no two-way relation (29N's pairs): a relation property is refused
/// before anything is asked of the model, and a text filled on a card that links a card
/// of the paired board leaves both halves of the link as they were. The fill is written
/// as every card patch is (`Store::patch_blocks_renumbering`), holding the board and the
/// boards paired with it in the order of their identifiers, as the sweep of recurring
/// templates does, so neither waits on the other in reverse.
#[tokio::test]
async fn autofill_writes_no_two_way_relation_and_keeps_the_pair_of_a_card_it_fills() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("이슈와 이어진 요약");
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true, "apiKey": ORG_KEY})).await;
    let board_id = create_autofill_board(admin, ROOT_WS, "private").await;
    let issues: Value = admin
        .post(
            &format!("{ROOT_WS}/boards"),
            &json!({"title": "Issues", "visibility": "private"}),
        )
        .await
        .created_json();
    let issues_id = id_of(&issues);
    let (link, back) = (new_id(), new_id());
    admin
        .patch(
            &format!("{ROOT_WS}/containers/{board_id}"),
            &json!({"updatedCardProperties": [{
                "id": link, "name": "Issues", "type": "relation",
                "pairedBoardId": issues_id, "pairedPropertyId": back,
            }]}),
        )
        .await
        .check_ok();
    let card = create_card(
        admin,
        ROOT_WS,
        &board_id,
        "연결된 카드",
        "이슈와 이어진 카드",
    )
    .await;
    let issue = create_card(admin, ROOT_WS, &issues_id, "이슈", "").await;
    admin
        .patch(
            &format!("{ROOT_WS}/cards/{card}"),
            &json!({"updatedProperties": { &link: [{"card": issue}] }}),
        )
        .await
        .check_ok();

    let refused = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [card], "propertyId": link, "preset": "summary"}),
    )
    .await;
    refused.check_status(StatusCode::BAD_REQUEST);
    assert!(
        fake.requests().is_empty(),
        "nothing is asked for a relation"
    );

    let filled: BoardAiAutofillResult = autofill(
        admin,
        ROOT_WS,
        &board_id,
        &json!({"cardIds": [card], "propertyId": "prop-summary", "preset": "summary"}),
    )
    .await
    .ok_json();
    assert_eq!(filled.items[0].status, BoardAiAutofillStatus::Updated);
    let saved: Value = admin
        .get(&format!("{ROOT_WS}/cards/{card}"))
        .await
        .ok_json();
    assert_eq!(saved["properties"]["prop-summary"], "이슈와 이어진 요약");
    assert_eq!(
        saved["properties"][&link][0]["card"],
        json!(issue),
        "{saved}"
    );
    let paired: Value = admin
        .get(&format!("{ROOT_WS}/cards/{issue}"))
        .await
        .ok_json();
    assert_eq!(
        paired["properties"][&back][0]["card"],
        json!(card),
        "{paired}"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

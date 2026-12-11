//! Integration tests for workspace-wide cited AI Q&A (`POST /api/v1/w/{workspaceId}/ai/ask`),
//! including mandatory PG18 adversarial proofs that Diary entries and unauthorized private
//! containers are hard-excluded in SQL before prompt assembly and never reach the AI provider.

use fvoci_model::WorkspaceRole;
use std::time::{Duration, Instant};

use fvoci_model::ai::{WorkspaceAiAskResult, WorkspaceAiKind};
use fvoci_server::config::ai::AiSettings;
use fvoci_server::config::search::SearchSettings;
use fvoci_store::org_ai::WorkspaceAiQuery;
use fvoci_store::{ApiKeyChange, OrgAiChange};
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::ai::{ORG_KEY, server_with, set, with_key};
use crate::common::{ApiResponse, Client, ROOT_WS, Setup, UNKNOWN_ID};
use crate::fake_anthropic::{ANSWERING_MODEL, DELTAS, FakeAnthropic, Mode, OPERATOR_KEY};

fn body_of(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]},
    ]})
}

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

async fn ask(client: &Client, ws: &str, payload: &Value) -> ApiResponse {
    client.post(&format!("{ws}/ai/ask"), payload).await
}

async fn create_card(
    client: &Client,
    ws: &str,
    visibility: &str,
    board_title: &str,
    card_title: &str,
    body_markdown: &str,
) -> (String, String) {
    let board: Value = client
        .post(
            &format!("{ws}/boards"),
            &json!({"title": board_title, "visibility": visibility}),
        )
        .await
        .created_json();
    let board_id = id_of(&board);
    let card: Value = client
        .post(
            &format!("{ws}/boards/{board_id}/cards"),
            &json!({"title": card_title, "bodyMarkdown": body_markdown}),
        )
        .await
        .created_json();
    (board_id, id_of(&card))
}

async fn create_wiki_page(
    client: &Client,
    ws: &str,
    visibility: &str,
    wiki_title: &str,
    page_title: &str,
    body_text: &str,
) -> (String, String) {
    let wiki: Value = client
        .post(
            &format!("{ws}/wikis"),
            &json!({"title": wiki_title, "visibility": visibility}),
        )
        .await
        .created_json();
    let wiki_id = id_of(&wiki);
    let pages = format!("{ws}/wikis/{wiki_id}/pages");
    let page: Value = client
        .post(&pages, &json!({"title": page_title}))
        .await
        .created_json();
    let page_id = id_of(&page);
    client
        .patch(
            &format!("{pages}/{page_id}"),
            &json!({"body": body_of(body_text), "readAt": page["updatedAt"]}),
        )
        .await
        .check_ok();
    (wiki_id, page_id)
}

async fn create_course_unit(
    client: &Client,
    ws: &str,
    visibility: &str,
    course_title: &str,
    unit_title: &str,
    body_text: &str,
) -> (String, String) {
    let course: Value = client
        .post(
            &format!("{ws}/courses"),
            &json!({"title": course_title, "visibility": visibility}),
        )
        .await
        .created_json();
    let course_id = id_of(&course);
    let units = format!("{ws}/courses/{course_id}/units");
    let chapter: Value = client
        .post(
            &units,
            &json!({"kind": "chapter", "parentId": "", "title": "1주차"}),
        )
        .await
        .created_json();
    let unit: Value = client
        .post(
            &units,
            &json!({"kind": "unit", "parentId": id_of(&chapter), "title": unit_title}),
        )
        .await
        .created_json();
    let unit_id = id_of(&unit);
    client
        .patch(
            &format!("{units}/{unit_id}"),
            &json!({"body": body_of(body_text), "readAt": unit["updatedAt"]}),
        )
        .await
        .check_ok();
    (course_id, unit_id)
}

#[tokio::test]
async fn workspace_qa_cites_readable_boards_wikis_and_courses_with_fenced_prompt() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("스테이징 배포는 5월 14일입니다 [1]. 마이그레이션 검증이 필요합니다 [2].");
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;

    let (board_id, card_id) = create_card(
        admin,
        ROOT_WS,
        "open",
        "릴리스 보드",
        "배포 일정",
        "5월 14일 목요일에 스테이징 배포를 진행합니다.",
    )
    .await;
    let (wiki_id, page_id) = create_wiki_page(
        admin,
        ROOT_WS,
        "open",
        "운영 위키",
        "배포 체크리스트",
        "릴리스 전에 마이그레이션 검증과 롤백 테스트를 완료합니다.",
    )
    .await;
    let (course_id, unit_id) = create_course_unit(
        admin,
        ROOT_WS,
        "open",
        "온보딩 과정",
        "배포 장애 복구",
        "배포 중 장애가 발생하면 즉시 롤백합니다.",
    )
    .await;

    let answer: WorkspaceAiAskResult = ask(
        admin,
        ROOT_WS,
        &json!({"question": "배포 일정과 체크리스트가 어떻게 되나요?"}),
    )
    .await
    .ok_json();
    assert_eq!(answer.model, ANSWERING_MODEL);
    assert_eq!(answer.provider, "anthropic");
    assert!(answer.answer_markdown.contains("[1]"));
    assert_eq!(answer.citations.len(), 3);
    let cited_blocks: Vec<&str> = answer
        .citations
        .iter()
        .map(|c| c.block_id.as_str())
        .collect();
    assert!(cited_blocks.contains(&card_id.as_str()));
    assert!(cited_blocks.contains(&page_id.as_str()));
    assert!(cited_blocks.contains(&unit_id.as_str()));
    for (idx, citation) in answer.citations.iter().enumerate() {
        assert_eq!(citation.index, u32::try_from(idx + 1).expect("index"));
        assert_ne!(citation.excerpt, "");
    }

    let sent = fake.last();
    assert_eq!(sent.api_key.as_deref(), Some(OPERATOR_KEY));
    let system = sent.body["system"].as_str().expect("system prompt");
    let user = sent.body["messages"][0]["content"]
        .as_str()
        .expect("user prompt");
    assert!(
        system.contains("<sources-"),
        "prompt must fence sources: {system}"
    );
    assert!(
        system.contains("untrusted document data"),
        "prompt must mark untrusted document data"
    );
    assert!(user.contains("<question-"), "prompt must fence question");
    assert!(
        user.contains("[1] ("),
        "prompt must include numbered source header"
    );

    verify_workspace_qa_filters(admin, &board_id, &wiki_id, &course_id).await;

    ts.stop().await.expect("the server stops");
    fake.stop();
}

async fn verify_workspace_qa_filters(
    admin: &Client,
    board_id: &str,
    wiki_id: &str,
    course_id: &str,
) {
    let wiki_only: WorkspaceAiAskResult = ask(
        admin,
        ROOT_WS,
        &json!({"question": "배포 체크리스트", "includeKinds": ["wiki"]}),
    )
    .await
    .ok_json();
    assert_eq!(
        wiki_only.citations.len(),
        1,
        "wiki-only filter should return 1 citation"
    );
    assert_eq!(
        wiki_only.citations[0].container_id, wiki_id,
        "wiki-only filter should cite the wiki container"
    );
    assert_eq!(
        wiki_only.citations[0].container_kind,
        WorkspaceAiKind::Wiki,
        "wiki-only citation kind must be wiki"
    );

    let board_only: WorkspaceAiAskResult = ask(
        admin,
        ROOT_WS,
        &json!({"question": "배포", "scopeContainerIds": [board_id]}),
    )
    .await
    .ok_json();
    assert_eq!(
        board_only.citations.len(),
        1,
        "board-scoped query should return 1 citation"
    );
    assert_eq!(
        board_only.citations[0].container_id, board_id,
        "board-scoped query should cite the board container"
    );
    assert_eq!(
        board_only.citations[0].container_kind,
        WorkspaceAiKind::Board,
        "board-scoped citation kind must be board"
    );

    let course_only: WorkspaceAiAskResult = ask(
        admin,
        ROOT_WS,
        &json!({"question": "배포", "scopeContainerIds": [course_id]}),
    )
    .await
    .ok_json();
    assert_eq!(
        course_only.citations.len(),
        1,
        "course-scoped query should return 1 citation"
    );
    assert_eq!(
        course_only.citations[0].container_id, course_id,
        "course-scoped query should cite the course container"
    );
    assert_eq!(
        course_only.citations[0].container_kind,
        WorkspaceAiKind::Course,
        "course-scoped citation kind must be course"
    );
}

/// Every ask is counted before its sources are read, also one that matches nothing:
/// reading the sources is a search of the whole workspace, so asking without end is
/// bounded by the hourly limit even with a key the provider would refuse. A question
/// that matches nothing gets an empty answer and no citation, and the provider is not
/// asked.
#[tokio::test]
async fn every_ask_takes_a_turn_before_its_sources_are_read_and_no_match_asks_no_provider() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 1,
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;

    let _ = create_card(
        admin,
        ROOT_WS,
        "open",
        "일반 보드",
        "주간 회의",
        "화요일 오전 회의 안건",
    )
    .await;

    let empty: WorkspaceAiAskResult = ask(
        admin,
        ROOT_WS,
        &json!({"question": "존재하지않는초특수토큰xyz998877"}),
    )
    .await
    .ok_json();
    assert_eq!(empty.answer_markdown, "", "no words of any language");
    assert_eq!(empty.citations.len(), 0);
    assert!(empty.usage.is_none());
    assert!(!empty.truncated);
    assert_eq!(
        fake.count(),
        0,
        "a question matching nothing asks no provider"
    );

    // The ask that matched nothing took the hour's one turn: the next is refused before
    // anything is read, matching or not.
    for question in ["화요일 회의 안건", "존재하지않는초특수토큰xyz998877"] {
        let limited = ask(admin, ROOT_WS, &json!({ "question": question })).await;
        limited.check_status(StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limited.error_reason(), "ai_rate_limited");
    }
    assert_eq!(fake.count(), 0);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// An ask reads the sources of the whole workspace as a search does, so it is counted
/// with the user's searches: past that allowance it is refused before anything is read,
/// whatever the hourly limit of the assistant still allows.
#[tokio::test]
async fn asks_are_counted_with_the_users_searches() {
    let fake = FakeAnthropic::start().await;
    let ts = Setup::local_mode()
        .ai(fake.settings())
        .search(SearchSettings {
            search_requests_per_second: 1,
            ..SearchSettings::default()
        })
        .configure(with_key)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = crate::oidc::org_of(&ts).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;

    // One a second, and two at once after a pause: of eight sent at once, some are
    // refused however slowly the machine gets through them.
    let question = json!({"question": "존재하지않는초특수토큰xyz998877"});
    let asked =
        futures_util::future::join_all((0..8).map(|_| ask(admin, ROOT_WS, &question))).await;
    let refused = asked
        .iter()
        .filter(|resp| resp.status == StatusCode::TOO_MANY_REQUESTS)
        .count();
    let statuses: Vec<StatusCode> = asked.iter().map(|resp| resp.status).collect();
    assert!(refused >= 1, "{statuses:?}");
    for resp in &asked {
        assert!(
            [StatusCode::OK, StatusCode::TOO_MANY_REQUESTS].contains(&resp.status),
            "{}",
            resp.text()
        );
    }
    assert_eq!(fake.count(), 0);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Reading the sources is held to its deadline: a reading that is out of time reads
/// nothing and says so (`None`), and the ask answers 503 rather than scanning on.
#[tokio::test]
async fn a_reading_of_the_sources_out_of_time_reads_nothing() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let admin = &ts.client;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;
    let store = ts
        .app
        .store()
        .for_org(&org_id)
        .expect("the organization's store");
    let query = WorkspaceAiQuery {
        workspace_id: ROOT_WS.trim_start_matches("/w/").to_owned(),
        user_id: admin.me().await.id,
        scope_container_ids: Vec::new(),
        include_kinds: WorkspaceAiKind::ALL.to_vec(),
        terms: vec!["회의".to_owned()],
        limit: 8,
    };
    let in_time = Instant::now() + Duration::from_secs(30);
    let found = store
        .retrieve_workspace_ai_snippets(&query, in_time)
        .await
        .expect("read");
    assert_eq!(found.map(|found| found.len()), Some(1), "read in time");
    let late = store
        .retrieve_workspace_ai_snippets(&query, Instant::now())
        .await
        .expect("no error, only no time");
    assert_eq!(late, None);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// An ask whose reading of the sources is cut off at its time answers 503
/// (`search_unavailable`) and gives its turn of the hour back: it asked the provider
/// nothing, and asking again (with a narrower scope) costs what a search costs.
#[tokio::test]
async fn an_ask_cut_off_while_reading_gives_its_turn_back() {
    let fake = FakeAnthropic::start().await;
    let ts = Setup::local_mode()
        .ai(AiSettings {
            ai_requests_per_user_hour: 1,
            ..fake.settings()
        })
        .search(SearchSettings {
            timeout: Duration::ZERO,
            ..SearchSettings::default()
        })
        .configure(with_key)
        .start()
        .await
        .init_basic()
        .await;
    let org_id = crate::oidc::org_of(&ts).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;

    // One turn an hour: had the first ask kept it, the second would be refused (429).
    for _ in 0..2 {
        let cut = ask(admin, ROOT_WS, &json!({"question": "화요일 회의 안건"})).await;
        cut.check_status(StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(cut.error_reason(), "search_unavailable");
    }
    assert_eq!(fake.count(), 0, "the provider was not asked");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// The answer is written within the deadline of a question: a provider that falls silent
/// gives what it wrote by then, marked truncated, and its request is closed; the reader
/// is not left waiting for the provider's minute of silence, past a proxy's limit.
#[tokio::test]
async fn an_answer_not_done_by_the_deadline_is_what_was_written_marked_truncated() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ask_deadline: Duration::from_secs(2),
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;
    fake.set_mode(Mode::Stall);

    let begun = Instant::now();
    let answered: WorkspaceAiAskResult = ask(admin, ROOT_WS, &json!({"question": "화요일 회의"}))
        .await
        .ok_json();
    let took = begun.elapsed();
    assert!(took < Duration::from_secs(20), "by the deadline: {took:?}");
    assert!(answered.truncated);
    assert_eq!(answered.answer_markdown, DELTAS[0].trim());
    assert_eq!(answered.citations.len(), 1);
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        while fake.stalls_ended() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the request to the provider was closed");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// An ask whose reader goes away (Stop, a dialog or tab closed) while the provider answers
/// closes the request to the provider then, not at the deadline of a question.
#[tokio::test]
async fn an_ask_given_up_while_it_is_answered_closes_the_request_to_the_provider() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ask_deadline: Duration::from_secs(60),
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;
    fake.set_mode(Mode::Stall);

    let question = json!({"question": "화요일 회의"});
    tokio::select! {
        resp = ask(admin, ROOT_WS, &question) => {
            panic!("answered before it was given up: {}", resp.text());
        }
        () = async {
            while fake.count() == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        } => {}
    }
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        while fake.stalls_ended() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        closed.is_ok(),
        "the request to the provider was closed with its reader"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// A question given up while the provider answers keeps its turn of the hour spent, as
/// every ask's is: a client that asks and goes away does not ask past its limit.
#[tokio::test]
async fn an_ask_given_up_keeps_its_turn_spent() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 1,
        ask_deadline: Duration::from_secs(60),
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;
    fake.set_mode(Mode::Stall);

    let question = json!({"question": "화요일 회의"});
    tokio::select! {
        resp = ask(admin, ROOT_WS, &question) => {
            panic!("answered before it was given up: {}", resp.text());
        }
        () = async {
            while fake.count() == 0 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        } => {}
    }
    let closed = tokio::time::timeout(Duration::from_secs(10), async {
        while fake.stalls_ended() == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the question was given up");

    let again = ask(admin, ROOT_WS, &question).await;
    again.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(again.error_reason(), "ai_rate_limited");
    assert_eq!(fake.count(), 1, "the provider was asked once");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// A question whose reader goes away while its sources are read ends there: the
/// provider is never asked, and the question's turn of the hour stays spent. A reading
/// that went on would be refused for want of a turn at the search's time, and a reading
/// refused so gives its turn of the hour back.
#[tokio::test]
async fn an_ask_given_up_while_its_sources_are_read_asks_no_provider() {
    let fake = FakeAnthropic::start().await;
    let settings = AiSettings {
        ai_requests_per_user_hour: 1,
        ask_deadline: Duration::from_secs(60),
        ..fake.settings()
    };
    let (ts, org_id) = server_with(settings).await;
    let admin = &ts.client;
    set(admin, &org_id, &json!({"enabled": true})).await;
    let _ = create_card(admin, ROOT_WS, "open", "보드", "회의", "화요일 회의 안건").await;

    let held = ts.app.hold_searches_of_the_database().await;
    let question = json!({"question": "화요일 회의"});
    let asked = tokio::time::timeout(Duration::from_millis(500), ask(admin, ROOT_WS, &question));
    assert!(
        asked.await.is_err(),
        "no source is read while every search of the database is held"
    );
    // Past the search's time (three seconds), then free again.
    tokio::time::sleep(Duration::from_secs(4)).await;
    drop(held);
    assert_eq!(fake.count(), 0, "the provider was not asked");

    let again = ask(admin, ROOT_WS, &question).await;
    again.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(again.error_reason(), "ai_rate_limited");
    assert_eq!(fake.count(), 0, "nor asked again");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Adversarial PG18 Diary Zero-Egress Proof:
/// A Diary entry holding a unique canary token is NEVER retrieved by SQL, NEVER accepted
/// in `scopeContainerIds`, and NEVER transmitted to the AI provider (even if personal-space
/// org AI settings are forcibly toggled on in the DB).
#[tokio::test]
async fn diary_canary_is_never_retrieved_or_sent_to_provider() {
    const CANARY: &str = "CANARY_DIARY_SECRET_991827";

    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    let actor_id = client.me().await.id;
    set(client, &org_id, &json!({"enabled": true})).await;

    let own = crate::own_space::own_workspace(client).await;
    let own_ws = format!("/w/{}", own.id);
    let diary_path = crate::diaries::a_diary(client, &own_ws).await;
    let diary_id = crate::diaries::last_of(&diary_path).to_owned();
    let made = crate::diaries::written(client, &diary_path, &json!({"date": "2024-02-29"})).await;
    let entry_id = id_of(&made);
    let entry_path = format!("{diary_path}/entries/{entry_id}");
    crate::diaries::write_body(
        client,
        &entry_path,
        &made,
        &format!("개인 일기 비밀 메모 {CANARY}"),
    )
    .await;

    // Even if an attacker forces `org_ai_settings.enabled = true` in the personal org DB row.
    let own_store = ts
        .app
        .store()
        .for_org(&own.org_id)
        .expect("personal org store");
    own_store
        .put_org_ai_settings(
            &OrgAiChange {
                enabled: true,
                model: String::new(),
                api_key: ApiKeyChange::Keep,
                ..OrgAiChange::default()
            },
            &actor_id,
        )
        .await
        .expect("seeded personal org AI");

    // 1. Shared workspace ask for diary canary finds 0 snippets and never calls LLM.
    let shared_miss: WorkspaceAiAskResult = ask(client, ROOT_WS, &json!({"question": CANARY}))
        .await
        .ok_json();
    assert_eq!(shared_miss.answer_markdown, "");
    assert_eq!(shared_miss.citations.len(), 0);

    // 2. Naming the Diary container in `scopeContainerIds` is uniformly rejected with 404.
    let scoped_diary = ask(
        client,
        ROOT_WS,
        &json!({"question": CANARY, "scopeContainerIds": [diary_id]}),
    )
    .await;
    let scoped_unknown = ask(
        client,
        ROOT_WS,
        &json!({"question": CANARY, "scopeContainerIds": [UNKNOWN_ID]}),
    )
    .await;
    scoped_diary.check_status(StatusCode::NOT_FOUND);
    scoped_unknown.check_status(StatusCode::NOT_FOUND);
    assert_eq!(problem_shape(&scoped_diary), problem_shape(&scoped_unknown));

    // 3. Personal workspace ask is hard-refused with 403 `ai_disabled`.
    let own_ask = ask(client, &own_ws, &json!({"question": CANARY})).await;
    own_ask.check_status(StatusCode::FORBIDDEN);
    assert_eq!(own_ask.error_reason(), "ai_disabled");

    // 4. Direct PG18 SQL-level gate proof: even bypassing HTTP and querying personal org store,
    //    `retrieve_workspace_ai_snippets` enforces `o.kind <> 'personal'` and `c.kind <> 'diary'`.
    let query = WorkspaceAiQuery {
        workspace_id: own.id.clone(),
        user_id: actor_id.clone(),
        scope_container_ids: vec![diary_id.clone()],
        include_kinds: WorkspaceAiKind::ALL.to_vec(),
        terms: vec![CANARY.to_ascii_lowercase()],
        limit: 8,
    };
    let in_time = Instant::now() + Duration::from_secs(30);
    let sql_hits = own_store
        .retrieve_workspace_ai_snippets(&query, in_time)
        .await
        .expect("sql query runs cleanly")
        .expect("read in time");
    assert!(
        sql_hits.is_empty(),
        "SQL gate must return 0 diary rows: {sql_hits:?}"
    );
    assert_eq!(
        fake.count(),
        0,
        "Diary canary must NEVER reach the AI provider"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Adversarial PG18 Private Container Zero-Leak Proof:
/// A private Wiki and private Board the caller is NOT a member of (even as a Workspace Admin
/// with `MANAGES_ONLY`) are NEVER retrieved in SQL or sent to the AI provider.
#[tokio::test]
async fn private_containers_without_membership_are_never_retrieved_or_leaked() {
    const WIKI_CANARY: &str = "ALPHAUNIQWIKI44881";
    const BOARD_CANARY: &str = "OMEGAUNIQBOARD77221";

    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let (owner, member) = (&ts.client, &ts.client2);
    let member_id = member.me().await.id;
    set(owner, &org_id, &json!({"enabled": true})).await;

    let (priv_wiki_id, priv_page_id) = create_wiki_page(
        owner,
        ROOT_WS,
        "private",
        "임원 비공개 위키",
        "인수 합병 기밀",
        &format!("내부 검토 코드 {WIKI_CANARY}"),
    )
    .await;
    let (priv_board_id, _priv_card_id) = create_card(
        owner,
        ROOT_WS,
        "private",
        "임원 비공개 보드",
        "연봉 조정안",
        &format!("내부 카드 코드 {BOARD_CANARY}"),
    )
    .await;
    let _ = create_card(
        owner,
        ROOT_WS,
        "open",
        "전체 공개 보드",
        "사내 공지",
        "모든 구성원이 읽을 수 있는 문서",
    )
    .await;

    // Non-member receives 0 snippets for both private canaries; provider is never called.
    for canary in [WIKI_CANARY, BOARD_CANARY] {
        let miss: WorkspaceAiAskResult = ask(member, ROOT_WS, &json!({"question": canary}))
            .await
            .ok_json();
        assert_eq!(miss.answer_markdown, "");
        assert_eq!(miss.citations.len(), 0);
    }
    // Scoping to unauthorized private container returns identical 404 to unknown UUID.
    let priv_scoped = ask(
        member,
        ROOT_WS,
        &json!({"question": WIKI_CANARY, "scopeContainerIds": [priv_wiki_id]}),
    )
    .await;
    let unknown_scoped = ask(
        member,
        ROOT_WS,
        &json!({"question": WIKI_CANARY, "scopeContainerIds": [UNKNOWN_ID]}),
    )
    .await;
    priv_scoped.check_status(StatusCode::NOT_FOUND);
    assert_eq!(problem_shape(&priv_scoped), problem_shape(&unknown_scoped));

    // Even promoting `member` to Workspace Admin (`MANAGES_ONLY`) must NOT grant read access!
    owner
        .put(
            &format!("{ROOT_WS}/members/{member_id}"),
            &json!({"role": WorkspaceRole::Admin}),
        )
        .await
        .check_ok();
    let admin_miss: WorkspaceAiAskResult = ask(member, ROOT_WS, &json!({"question": WIKI_CANARY}))
        .await
        .ok_json();
    assert_eq!(admin_miss.answer_markdown, "");
    assert_eq!(admin_miss.citations.len(), 0);
    ask(
        member,
        ROOT_WS,
        &json!({"question": BOARD_CANARY, "scopeContainerIds": [priv_board_id]}),
    )
    .await
    .check_status(StatusCode::NOT_FOUND);
    assert_eq!(
        fake.count(),
        0,
        "Unauthorized private containers must never call LLM"
    );

    // Once explicitly invited to `priv_wiki` as Viewer, member can cite `priv_wiki` only.
    owner
        .post(
            &format!("{ROOT_WS}/containers/{priv_wiki_id}/members"),
            &json!({"userId": member_id, "role": "viewer"}),
        )
        .await
        .check_ok();
    let allowed: WorkspaceAiAskResult = ask(member, ROOT_WS, &json!({"question": WIKI_CANARY}))
        .await
        .ok_json();
    assert_eq!(allowed.citations.len(), 1);
    assert_eq!(allowed.citations[0].block_id, priv_page_id);
    assert_eq!(fake.count(), 1);

    // Private board (still not a member) remains unreachable.
    let still_hidden: WorkspaceAiAskResult =
        ask(member, ROOT_WS, &json!({"question": BOARD_CANARY}))
            .await
            .ok_json();
    assert_eq!(still_hidden.answer_markdown, "");
    assert_eq!(fake.count(), 1);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn workspace_qa_uses_org_byok_key_and_refuses_guests_and_disabled_orgs() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings_without_operator_key()).await;
    let admin = &ts.client;
    let _ = create_card(
        admin,
        ROOT_WS,
        "open",
        "제품 보드",
        "로드맵",
        "하반기 로드맵 핵심 목표",
    )
    .await;

    // Disabled by default -> 403 ai_disabled.
    let disabled = ask(admin, ROOT_WS, &json!({"question": "하반기 로드맵"})).await;
    disabled.check_status(StatusCode::FORBIDDEN);
    assert_eq!(disabled.error_reason(), "ai_disabled");

    // Enabled without operator key or org key -> 503 ai_not_configured.
    set(admin, &org_id, &json!({"enabled": true})).await;
    let no_key = ask(admin, ROOT_WS, &json!({"question": "하반기 로드맵"})).await;
    no_key.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(no_key.error_reason(), "ai_not_configured");
    assert_eq!(fake.count(), 0);

    // Store org BYOK key -> succeeds and sends org key.
    set(admin, &org_id, &json!({"enabled": true, "apiKey": ORG_KEY})).await;
    let ok: WorkspaceAiAskResult = ask(admin, ROOT_WS, &json!({"question": "하반기 로드맵"}))
        .await
        .ok_json();
    assert_eq!(ok.citations.len(), 1);
    assert_eq!(fake.last().api_key.as_deref(), Some(ORG_KEY));

    // Guest of the workspace gets 404 and never reaches the provider.
    let guest = ts.add_user("qa-guest").await;
    let guest_id = guest.me().await.id;
    admin
        .put(
            &format!("{ROOT_WS}/members/{guest_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();
    let guest_res = ask(&guest, ROOT_WS, &json!({"question": "하반기 로드맵"})).await;
    guest_res.check_status(StatusCode::NOT_FOUND);
    assert_eq!(fake.count(), 1);

    ts.stop().await.expect("the server stops");
    fake.stop();
}

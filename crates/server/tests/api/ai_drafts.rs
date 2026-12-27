//! What the assistant drafts from a document (action items and flashcards) and the papers
//! its answers cite, against the fake provider: what the provider wrote is checked before
//! any of it is answered, only what the document says is sent, and nothing of a diary or
//! of a library of one's own.

use std::time::{Duration, Instant};

use fvoci_model::ai::{AiActionItem, AiDrafts, WorkspaceAiAskResult};
use fvoci_model::{AiAssistResult, fsrs::FsrsCardKind};
use fvoci_store::paper::{PaperPassageQuery, PassageMatch};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::ai::{Place, a_page, asked, assist, server_with, set, with_key};
use crate::common::{ApiResponse, Client, ROOT_WS, Setup, UNKNOWN_ID};
use crate::fake_anthropic::FakeAnthropic;
use crate::plans::{check_plan_limit, on as entitlements_on, set_plan};

async fn assist_of(client: &Client, place: &Place, action: &str, excerpt: &str) -> ApiResponse {
    let mut request = asked(place, action);
    request["excerpt"] = excerpt.into();
    client
        .post(&format!("{}/ai/assist", place.ws), &request)
        .await
}

#[tokio::test]
async fn drafts_are_answered_checked_and_whole() {
    let fake = FakeAnthropic::start().await;
    let (ts, org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    set(client, &org_id, &json!({"enabled": true})).await;
    let page = a_page(client, ROOT_WS).await;

    fake.set_answer(
        "```json\n[{\"title\": \"<img onerror=x> 배포\", \"dueDate\": \"2027-01-15\"},\
         {\"title\": \"문서\", \"dueDate\": \"곧\", \"notes\": null}, {\"notes\": \"이름 없음\"}]\n```",
    );
    let expected = AiDrafts::ActionItems {
        items: vec![
            AiActionItem {
                title: "<img onerror=x> 배포".to_owned(),
                notes: None,
                due_date: Some("2027-01-15".to_owned()),
            },
            AiActionItem {
                title: "문서".to_owned(),
                notes: None,
                due_date: None,
            },
        ],
    };
    let whole: AiAssistResult = assist(client, &page, "extract_actions").await.ok_json();
    assert_eq!(whole.drafts, Some(expected));
    assert_eq!(whole.result, "", "the JSON itself is not answered");
    let sent = fake.last().body.to_string();
    assert!(sent.contains("회의에서 정한 일을 적는다"), "{sent}");

    // The stream tells no piece of the JSON: the drafts come whole, at its end.
    let streamed = Client::send(
        client
            .request(Method::POST, &format!("{ROOT_WS}/ai/assist"))
            .header("accept", "text/event-stream")
            .json(&asked(&page, "extract_actions")),
    )
    .await
    .text();
    assert!(!streamed.contains("event: delta"), "{streamed}");
    assert!(streamed.contains("\"kind\":\"action_items\""), "{streamed}");

    fake.set_answer(r#"[{"kind": "cloze", "front": "{{c1::회의}}에서 정한다", "back": ""}]"#);
    let cards: AiAssistResult = assist(client, &page, "draft_flashcards").await.ok_json();
    let Some(AiDrafts::Flashcards { items }) = cards.drafts else {
        panic!("flashcards: {:?}", cards.drafts);
    };
    assert_eq!(items[0].kind, FsrsCardKind::Cloze);

    // Prose where a list was asked for is a failure, not a document that names nothing.
    fake.set_answer("할 일을 찾지 못했습니다.");
    let prose = assist(client, &page, "extract_actions").await;
    prose.check_status(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(prose.error_reason(), "ai_unavailable");

    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn an_excerpt_is_sent_only_if_the_document_says_it_and_nothing_of_a_diary_is() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("[]");
    let (ts, org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    set(client, &org_id, &json!({"enabled": true})).await;
    let page = a_page(client, ROOT_WS).await;
    let own = crate::own_space::own_workspace(client).await;
    let own_ws = format!("/w/{}", own.id);
    let diary = crate::diaries::a_diary(client, &own_ws).await;
    let made = crate::diaries::written(client, &diary, &json!({"date": "2024-02-29"})).await;
    let entry = made["id"].as_str().expect("an id").to_owned();
    crate::diaries::write_body(client, &format!("{diary}/entries/{entry}"), &made, "비밀").await;
    let guest = ts.add_user("drafts-guest").await;
    let guest_id = guest.me().await.id;
    client
        .put(
            &format!("{ROOT_WS}/members/{guest_id}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();

    for action in ["extract_actions", "draft_flashcards"] {
        for ws in [own_ws.as_str(), ROOT_WS] {
            let of_the_diary = Place {
                ws: ws.to_owned(),
                container: crate::diaries::last_of(&diary).to_owned(),
                block: entry.clone(),
            };
            assist(client, &of_the_diary, action)
                .await
                .check_not_found();
            assist_of(client, &of_the_diary, action, "비밀")
                .await
                .check_not_found();
        }
        assist(&guest, &page, action).await.check_not_found();
        // Words of the diary under the name of a page are words the page does not say.
        let borrowed = assist_of(client, &page, action, "회의에서\n비밀").await;
        borrowed.check_bad_request();
        assert_eq!(borrowed.check_problem()["errors"][0]["pointer"], "/excerpt");
    }
    assert_eq!(fake.count(), 0, "nothing was sent");

    let picked = assist_of(client, &page, "draft_flashcards", " 정한 일을 ").await;
    let picked: AiAssistResult = picked.ok_json();
    assert_eq!(picked.drafts, Some(AiDrafts::Flashcards { items: vec![] }));
    let sent = fake.last().body.to_string();
    assert!(sent.contains("정한 일을"), "{sent}");
    assert!(
        !sent.contains("회의에서"),
        "the rest was not picked: {sent}"
    );

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// Two papers are put in the caller's library, and `shared2024`, which is returned, is
/// shared with the workspace.
async fn a_shared_paper(client: &Client) -> Value {
    let bib = "@article{shared2024,\n title = {Alignment of 회의 transcripts},\n year = {2024}\n}\n\
               @article{own2024,\n title = {Unpublished 회의 alignment draft},\n year = {2024}\n}\n";
    let imported: Value = Client::send(
        client
            .request(
                Method::POST,
                &format!("{ROOT_WS}/library/import/bibliography?format=bibtex"),
            )
            .header("Content-Type", "text/plain")
            .body(bib),
    )
    .await
    .ok_json();
    let shared = imported["items"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["citekey"] == "shared2024"))
        .expect("the shared paper");
    let share = json!({"items": [{"libraryId": shared["libraryId"], "itemKey": shared["itemKey"]}],
        "visibility": "workspace"});
    client
        .post(&format!("{ROOT_WS}/library/visibility"), &share)
        .await
        .check_ok();
    shared.clone()
}

#[tokio::test]
async fn an_answer_cites_the_papers_everyone_reads_and_none_of_ones_own() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("정렬은 회의에서 정했고 [1] 논문이 뒷받침합니다 [2].");
    let (ts, org_id) = server_with(fake.settings()).await;
    let client = &ts.client;
    set(client, &org_id, &json!({"enabled": true})).await;
    let page = a_page(client, ROOT_WS).await;
    let shared = a_shared_paper(client).await;
    let ask = async |request: Value| -> WorkspaceAiAskResult {
        client
            .post(&format!("{ROOT_WS}/ai/ask"), &request)
            .await
            .ok_json()
    };
    let answer = ask(json!({"question": "회의 alignment는?"})).await;
    assert_eq!(answer.citations[0].block_id, page.block);
    let cited: Vec<_> = answer
        .papers
        .iter()
        .map(|paper| (paper.index, paper.citekey.as_str()))
        .collect();
    assert_eq!(cited, [(2, "shared2024")], "after the page, and it alone");
    assert_eq!(shared["itemKey"], answer.papers[0].item_key.as_str());
    let sent = fake.last().body.to_string();
    assert!(sent.contains("[2] (paper / shared2024)"), "{sent}");
    assert!(!sent.contains("Unpublished"), "one's own paper: {sent}");

    // The papers are read for who works in the workspace now, whoever asks the store.
    let guest = ts.add_user("papers-guest").await.me().await.id;
    client
        .put(
            &format!("{ROOT_WS}/members/{guest}"),
            &json!({"role": "guest"}),
        )
        .await
        .check_ok();
    let store = ts.app.store().for_org(&org_id).expect("the store");
    let passages = async |caller: &str, words: &[&str]| {
        let query = PaperPassageQuery {
            caller_id: caller.to_owned(),
            workspace_id: ROOT_WS.trim_start_matches("/w/").to_owned(),
            terms: words.iter().map(|&word| word.to_owned()).collect(),
            limit: 3,
        };
        let in_time = Instant::now() + Duration::from_secs(30);
        let read = store.paper_passages(&query, in_time).await.expect("read");
        let found = read.expect("in time").into_iter();
        found.map(|paper| paper.matched).collect::<Vec<_>>()
    };
    let me = client.me().await.id;
    for (caller, words, matched) in [
        (&*me, ["회의", "alignment"], vec![PassageMatch::EveryWord]),
        (&*me, ["회의", "펭귄"], vec![PassageMatch::SomeWords]),
        (&*guest, ["회의", "alignment"], vec![]),
        (UNKNOWN_ID, ["회의", "alignment"], vec![]),
    ] {
        assert_eq!(
            passages(caller, &words).await,
            matched,
            "{caller} {words:?}"
        );
    }

    // Papers that are not read in time take no document from the answer.
    let held = crate::search_bounds::hold(&ts, "library_pages").await;
    let late = ask(json!({"question": "회의 alignment는?"})).await;
    assert_eq!((late.citations.len(), late.papers.len()), (1, 0));
    held.await.expect("let go");

    // A question asked of some containers or kinds of them is answered from those alone.
    for scoped in [
        json!({"question": "회의 alignment는?", "includeKinds": ["wiki"]}),
        json!({"question": "회의 alignment는?", "scopeContainerIds": [page.container]}),
    ] {
        assert_eq!(ask(scoped).await.papers.len(), 0);
    }

    ts.stop().await.expect("the server stops");
    fake.stop();
}

#[tokio::test]
async fn flashcards_the_plan_has_none_of_are_refused_before_anything_is_sent() {
    let fake = FakeAnthropic::start().await;
    fake.set_answer("[]");
    let ts = Setup::local_mode()
        .ai(fake.settings())
        .configure(with_key)
        .configure(entitlements_on)
        .start()
        .await
        .init_basic()
        .await;
    set_plan(&ts, "can_use_fsrs", "false").await;
    let org_id = crate::oidc::org_of(&ts).await;
    let client = &ts.client;
    set(client, &org_id, &json!({"enabled": true})).await;
    let page = a_page(client, ROOT_WS).await;

    let refused = assist(client, &page, "draft_flashcards").await;
    check_plan_limit(&refused, "can_use_fsrs");
    assert_eq!(fake.count(), 0, "nothing was sent");
    assist(client, &page, "extract_actions").await.check_ok();

    ts.stop().await.expect("the server stops");
    fake.stop();
}

/// What an answer is saved as: the page and its body, or neither.
#[tokio::test]
async fn a_page_is_made_with_its_body_or_not_at_all() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let client = &ts.client;
    let pages = format!(
        "{ROOT_WS}/wikis/{}/pages",
        a_page(client, ROOT_WS).await.container
    );
    let doc = |node: &str| {
        json!({"type": "doc", "content": [
            {"type": node, "content": [{"type": "text", "text": "근거"}]},
        ]})
    };
    let whole = json!({"title": "답", "body": doc("paragraph")});
    let made: Value = client.post(&pages, &whole).await.created_json();
    let id = made["id"].as_str().expect("an id");
    let read: Value = client.get(&format!("{pages}/{id}")).await.ok_json();
    assert_eq!(read["body"], whole["body"]);

    let refused = json!({"title": "거절", "body": doc("script")});
    let refused = client.post(&pages, &refused).await;
    refused.check_bad_request();
    let pointer = refused.check_problem()["errors"][0]["pointer"].to_string();
    assert!(pointer.starts_with("\"/body"), "{pointer}");
    let listed: Vec<Value> = client.get(&pages).await.ok_json();
    assert_eq!(listed.len(), 2, "the page of the setup and the one made");

    ts.stop().await.expect("the server stops");
}

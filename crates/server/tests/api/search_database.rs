//! The search of what cards and pages say in the database: by the words of the titles
//! and the bodies as the analyzer reads them, behind the API; a search that runs past
//! its time is a 503, and a user searches only so often.

use std::time::{Duration, Instant};

use fvoci_model::{Container, ContainerVisibility, SearchHit, new_id};
use fvoci_server::config::search::SearchSettings;
use reqwest::StatusCode;

use crate::boards::new_board;
use crate::common::{Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::content_search::{new_card, search, search_with, stored_card};
use crate::search_pages::{new_page, new_wiki};
use fvoci_store::testing::time_sql;

/// The identifiers a search found, in its order.
fn ids(hits: &[SearchHit]) -> Vec<String> {
    hits.iter().map(|hit| hit.id.clone()).collect()
}

/// What a search finds, in its order.
async fn hits(client: &Client, parameters: &[(&str, &str)]) -> Vec<SearchHit> {
    search_with(client, TEST_WS, parameters).await.ok_json()
}

/// Says that a card or a page was last changed at `at`, so that the order of the
/// most recently changed is known.
async fn changed_at(th: &TestServer, id: &str, at: i64) {
    th.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE blocks SET updated_at = {} WHERE id = '{id}'",
            time_sql(at)
        ))
        .await
        .expect("the time of the change is set");
}

/// The stretches of a snippet.
fn shown(hit: &SearchHit) -> Vec<(&str, bool)> {
    hit.snippet
        .iter()
        .map(|part| (part.text.as_str(), part.matched))
        .collect()
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "every way the letters are matched, on one board"
)]
async fn the_letters_of_titles_and_bodies_are_found() {
    // Many searches in a row: no limit to how often.
    let th = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 0,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    let board: Container = th
        .client
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Open,
            "Support",
        ))
        .await
        .created_json();
    let made = async |title: &str, text: &str, at: i64| {
        let card = new_card(&th.client, &board.id, title, text).await;
        changed_at(&th, &card.id, at).await;
        card.id
    };
    // The title holds the word: first, though changed longest ago.
    let titled = made("환불 안내", "7일 안에 신청한다", 1000).await;
    let rule = made("고객 응대", "결제 후 환불규정을 따른다", 2000).await;
    let asked = made("문의", "환불 문의가 왔다", 3000).await;
    let deploy = made("배포 일정", "다음 주에 배포합니다", 4000).await;
    // Each says the word in one case only, in its body alone.
    let api = made("Guide", "The REST API uses tokens", 5000).await;
    let lower_api = made("Notes", "an api of ours", 4500).await;
    let summer = made("Été", "plage", 6000).await;
    let signs = made("할인율", r"100% 할인_코드 C:\temp", 7000).await;
    let hundred = made("인원", "100명 할인 코드", 8000).await;
    let wiki = new_wiki(&th.client).await;
    let page = new_page(&th.client, &wiki, "", "쪽", "환불 절차를 적는다").await;
    changed_at(&th, &page.id, 500).await;

    let config = th.anonymous().get("/client-config").await.value();
    let refund = hits(&th.client, &[("q", "환불")]).await;
    let every_word = hits(&th.client, &[("q", "환불  규정")]).await;
    let an_ending = hits(&th.client, &[("q", "배포하다")]).await;
    let a_stem = hits(&th.client, &[("q", "배포")]).await;
    let upper = hits(&th.client, &[("q", "API")]).await;
    let lower = hits(&th.client, &[("q", "api")]).await;
    let accents = [
        hits(&th.client, &[("q", "été")]).await,
        hits(&th.client, &[("q", "ÉTÉ")]).await,
        hits(&th.client, &[("q", "Été")]).await,
    ];
    let percent = hits(&th.client, &[("q", "100%")]).await;
    let underscore = hits(&th.client, &[("q", "_")]).await;
    let backslash = hits(&th.client, &[("q", r"\")]).await;
    let pages = hits(&th.client, &[("q", "환불"), ("kind", "page")]).await;
    let cards = hits(&th.client, &[("q", "환불"), ("kind", "card")]).await;
    let one = hits(&th.client, &[("q", "환불"), ("limit", "1")]).await;
    let nul = search(&th.client, TEST_WS, "환\0불").await;
    let blank = hits(&th.client, &[("q", "   ")]).await;
    // The second user reads a board of their own, which does not hold the word.
    let theirs: Container = th
        .client2
        .create_board(&new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            "Theirs",
        ))
        .await
        .created_json();
    new_card(&th.client2, &theirs.id, "다른 말", "다른 말").await;
    let unjoined = hits(&th.client2, &[("q", "환불")]).await;
    th.teardown().await;

    assert_eq!(config["searchEnabled"], true, "{config}");
    assert_eq!(
        ids(&refund),
        [titled.clone(), asked.clone(), rule.clone(), page.id.clone()],
        "the title first, then the most recently changed, a page among the cards"
    );
    let rule_hit = refund.iter().find(|hit| hit.id == rule).expect("found");
    assert_eq!(
        shown(rule_hit),
        [
            ("결제 후 ", false),
            ("환불", true),
            ("규정을 따른다", false)
        ]
    );
    assert_eq!(rule_hit.title, "고객 응대");
    assert_eq!(rule_hit.container_id.as_ref(), Some(&board.id));
    assert_eq!(
        ids(&every_word),
        std::slice::from_ref(&rule),
        "every word, in the title or the body"
    );
    assert_eq!(
        ids(&an_ending),
        std::slice::from_ref(&deploy),
        "an ending is taken off: the stem is asked for"
    );
    assert_eq!(ids(&a_stem), [deploy]);
    let both = [api, lower_api];
    assert_eq!(ids(&upper), both, "the upper case finds the lower");
    assert_eq!(ids(&lower), both, "and the lower the upper");
    assert_eq!(
        shown(&lower[0]),
        [("The REST ", false), ("API", true), (" uses tokens", false)]
    );
    assert_eq!(
        accents.map(|found| ids(&found)),
        [vec![summer.clone()], vec![summer.clone()], vec![summer]],
        "the letters of every script are found in either case"
    );
    assert_eq!(
        ids(&percent),
        [hundred, signs],
        "a % is no letter: 100 is asked for, the most recently changed first"
    );
    assert_eq!(
        ids(&underscore),
        Vec::<String>::new(),
        "a mark alone finds nothing"
    );
    assert_eq!(ids(&backslash), Vec::<String>::new(), r"nor a \ alone");
    assert_eq!(ids(&pages), std::slice::from_ref(&page.id));
    assert_eq!(cards.len(), 3);
    assert_eq!(ids(&one), std::slice::from_ref(&titled));
    assert_eq!(nul.ok_json::<Vec<SearchHit>>(), [], "no text holds a NUL");
    assert_eq!(blank, []);
    assert_eq!(
        ids(&unjoined),
        [titled, asked, rule],
        "an open board is searched without joining, while the private wiki stays hidden"
    );
}

#[tokio::test]
async fn a_search_of_the_database_that_runs_past_its_time_is_a_503() {
    let th = Setup::native()
        .search(SearchSettings {
            timeout: Duration::ZERO,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    th.create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    let late = search(&th.client, TEST_WS, "환불").await;
    let me = th.client.get("/users/me").await;
    th.teardown().await;

    late.check_status(StatusCode::SERVICE_UNAVAILABLE);
    let problem = late.check_problem();
    assert_eq!(problem["reason"], "search_unavailable", "{problem}");
    assert_eq!(problem["type"], "/problems/search-unavailable");
    me.check_ok();
}

#[tokio::test]
async fn a_user_searches_the_database_only_so_often() {
    let th = Setup::native()
        .search(SearchSettings {
            search_requests_per_second: 1,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    th.create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;

    // One a second, and two at once after a pause: of eight at once, some wait.
    let sent = Instant::now();
    let answers =
        futures_util::future::join_all((0..8).map(|_| search(&th.client, TEST_WS, "환불"))).await;
    // Two at once, and one more for every second the eight took.
    let most = 2 + usize::try_from(sent.elapsed().as_secs()).expect("seconds") + 1;
    let other = search(&th.client2, TEST_WS, "환불").await;
    th.teardown().await;

    let limited = answers
        .iter()
        .filter(|answer| answer.status == StatusCode::TOO_MANY_REQUESTS)
        .count();
    let answered = answers
        .iter()
        .filter(|answer| answer.status == StatusCode::OK)
        .count();
    assert_eq!(limited + answered, 8, "answered, or told to wait");
    assert!(answered >= 1 && limited >= 1, "{answered} answered");
    assert!(answered <= most, "{answered} answered, of at most {most}");
    other.check_ok();
}

#[tokio::test]
async fn a_user_of_a_thousand_and_one_boards_finds_in_them_all_and_nothing_of_another() {
    let th = Setup::native().start().await.init_basic().await;
    let user1 = th.client.me().await.id;
    let mut last = String::new();
    for number in 0..1001 {
        let mut board = new_board(
            TEST_WORKSPACE_ID,
            ContainerVisibility::Private,
            &format!("b{number}"),
        );
        board.id = new_id();
        th.app
            .store()
            .insert_container_with_admin(&mut board, &user1)
            .await
            .expect("a board is stored");
        last = board.id;
    }
    let mine = new_card(&th.client, &last, "내 카드", "환불").await;
    // Of the same workspace, on a board the user is not on.
    let stranger = th.stranger_in(TEST_WORKSPACE_ID).await;
    let theirs = crate::boards::board_with_admin(
        &th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Private, "Theirs"),
        &stranger,
    )
    .await;
    stored_card(th.app.store(), &theirs.id, "남의 환불 카드").await;

    let found = hits(&th.client, &[("q", "환불"), ("limit", "7")]).await;
    th.teardown().await;

    assert_eq!(
        ids(&found),
        [mine.id],
        "the last of a thousand and one boards"
    );
}

/// A user of more containers than a statement names is searched for in the whole
/// workspace: the database answers every card that matches there, of boards they are
/// not on too, and the check of each hit against what they read (`check_hits`) is
/// then all that keeps another's private board out.
#[tokio::test]
async fn past_the_containers_a_statement_names_a_private_board_of_another_is_left_out() {
    let th = Setup::native()
        .search(SearchSettings {
            most_listed_containers: 1,
            ..SearchSettings::default()
        })
        .start()
        .await
        .init_basic()
        .await;
    let first = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let second = th
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Private)
        .await;
    let one = new_card(&th.client, &first.id, "첫 환불", "첫째 본문").await;
    let other = new_card(&th.client, &second.id, "둘째 환불", "둘째 본문").await;
    let stranger = th.stranger_in(TEST_WORKSPACE_ID).await;
    let theirs = crate::boards::board_with_admin(
        &th,
        new_board(TEST_WORKSPACE_ID, ContainerVisibility::Private, "Theirs"),
        &stranger,
    )
    .await;
    stored_card(th.app.store(), &theirs.id, "남의 환불 카드").await;

    let found = hits(&th.client, &[("q", "환불"), ("limit", "10")]).await;
    th.teardown().await;

    let mut found = ids(&found);
    found.sort();
    let mut mine = vec![one.id, other.id];
    mine.sort();
    assert_eq!(
        found, mine,
        "theirs, and nothing of the stranger's private board"
    );
}

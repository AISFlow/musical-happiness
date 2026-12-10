//! The golden set of the workspace search: how people write Korean (particles, endings,
//! compounds written together or apart), the other scripts beside it (identifiers,
//! versions, file names, full-width letters, a decomposed Hangul pasted from macOS),
//! and what is not to be found. Each text is the body of a card of its own; each query
//! is asked of the workspace, and finds that card or does not.

use crate::attachment_search::{index, insert_card_with_files};
use crate::common;
use crate::search_index::found_now;

/// (the body, the query, whether the query finds it).
const GOLDEN: [(&str, &str, bool); 24] = [
    (
        "결제 후 7일이 지나면 환불규정을 따라 처리합니다.",
        "환불 규정",
        true,
    ),
    (
        "결제 후 7일이 지나면 환불규정을 따라 처리합니다.",
        "환불규정",
        true,
    ),
    (
        "결제 후 7일이 지나면 환불규정을 따라 처리합니다.",
        "환불",
        true,
    ),
    (
        "결제 후 7일이 지나면 환불규정을 따라 처리합니다.",
        "결제",
        true,
    ),
    ("보고서를 작성했습니다", "보고서 작성", true),
    ("보고서를 작성했습니다", "보고서작성", true),
    ("새 버전을 배포합니다", "배포하다", true),
    ("새 버전을 배포합니다", "배포", true),
    ("협력사와 계약을 맺었다", "협력", true),
    ("협력사와 계약을 맺었다", "계약", true),
    ("서울특별시 강남구 사무실", "서울", true),
    ("데이터베이스 마이그레이션 계획", "마이그레이션", true),
    ("getUserName 함수를 고친다", "user name", true),
    ("getUserName 함수를 고친다", "getusername", true),
    ("v1.2.3 릴리스 노트", "1.2.3", true),
    ("README.md 파일을 읽어 주세요", "readme", true),
    ("PostgreSQL 18에서 검색합니다", "postgresql", true),
    ("ＡＢＣ 전각 글자", "abc", true),
    (
        "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF} 문서",
        "한글",
        true,
    ),
    ("주간 회의록 정리", "월간", false),
    (
        "결제 후 7일이 지나면 환불규정을 따라 처리합니다.",
        "배송",
        false,
    ),
    ("고양이 사진 모음", "강아지", false),
    ("새 버전을 배포합니다", "배포 중단", false),
    ("협력사와 계약을 맺었다", "계약 해지", false),
];

#[tokio::test]
async fn the_golden_set_finds_what_it_is_to_and_nothing_else() {
    let test = common::setup().await;
    let store = &test.store;
    let user_id = common::user(store, "golden").await;
    let workspace_id = common::workspace(store).await;
    let board = common::create_test_boards(store, &workspace_id, &user_id, 1)
        .await
        .remove(0);
    let mut cards = std::collections::BTreeMap::new();
    for (body, _, _) in GOLDEN {
        if !cards.contains_key(body) {
            let card = insert_card_with_files(store, &board.id, &user_id, "카드", body, &[]).await;
            cards.insert(body, card.id);
        }
    }
    index(store).await;
    let mut wrong = Vec::new();
    for (body, query, finds) in GOLDEN {
        let found = found_now(store, &workspace_id, query).await;
        if found.contains(&cards[body]) != finds {
            wrong.push(format!(
                "{query:?} in {body:?}: found {found:?}, to find: {finds}"
            ));
        }
    }
    test.teardown().await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

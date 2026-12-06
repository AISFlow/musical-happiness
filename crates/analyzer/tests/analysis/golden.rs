//! Korean as it is stored and asked for. What a text analyzes to is what every stored
//! `tsvector` of [`fvoci_analyzer::ANALYZER_VERSION`] holds: a change to any line here
//! is a change of the version (the crate's documentation, "Versions").

use fvoci_analyzer::{analyze, analyze_query};
use unicode_normalization::UnicodeNormalization as _;

use super::{finds, tsquery};

/// A text, the lexemes of its best reading and those the next reading adds as the
/// index holds them, and the `tsquery` of it typed as a query.
type Golden = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const KOREAN: [Golden; 18] = [
    (
        "보고서를 작성했습니다",
        "보고 서 -0 보고서 작성",
        "",
        Some("('보고서' | '보고' <-> '서') & '작성'"),
    ),
    (
        "보고서",
        "보고 서 -0 보고서",
        "",
        Some("('보고서' | '보고' <-> '서')"),
    ),
    (
        "주간 보고서",
        "주간 보고 서 -0 보고서",
        "",
        Some("'주간' & ('보고서' | '보고' <-> '서')"),
    ),
    (
        "보고서작성",
        "보고 서 -0 보고서 작성",
        "",
        Some("('보고서' | '보고' <-> '서') & '작성'"),
    ),
    (
        "보고서 작성",
        "보고 서 -0 보고서 작성",
        "",
        Some("('보고서' | '보고' <-> '서') & '작성'"),
    ),
    (
        "회의록에서 프로젝트일정을 찾았다",
        "회의 록 -0 회의록 프로젝트 일정 찾",
        "",
        Some("('회의록' | '회의' <-> '록') & '프로젝트' & '일정' & '찾'"),
    ),
    (
        "서울대학교병원 예약",
        "서울 대 학교 -0 대학교 병원 예약",
        "-0 서울대",
        Some("'서울' & ('대학교' | '대' <-> '학교') & '병원' & '예약'"),
    ),
    (
        "환불규정을 확인하세요",
        "환불 규정 확인",
        "",
        Some("'환불' & '규정' & '확인'"),
    ),
    ("배포합니다", "배포", "", Some("'배포'")),
    ("배포하다", "배포", "-0 하다", Some("'배포'")),
    ("도와주세요", "돕", "-0 주세요", Some("'돕'")),
    (
        "카카오톡으로 공유했어요",
        "카카오 톡 -0 카카오톡 공유",
        "",
        Some("('카카오톡' | '카카오' <-> '톡') & '공유'"),
    ),
    (
        "뒷거래 의혹",
        "거래 -0 뒷거래 의혹",
        "",
        Some("('뒷거래' | '거래') & '의혹'"),
    ),
    ("긴긴밤", "밤 -0 긴긴밤", "", Some("('긴긴밤' | '밤')")),
    ("을를이가", "을 이가", "", Some("'을' & '이가'")),
    ("ㅋㅋㅋ", "", "", None),
    (
        "협력사 미팅 일정",
        "협 력사 미팅 일정",
        "-0 협력",
        Some("'협' & '력사' & '미팅' & '일정'"),
    ),
    (
        "주간협력사 회의",
        "간협 력사 회의",
        "-0 주간 -0 협력",
        Some("'간협' & '력사' & '회의'"),
    ),
];

#[test]
fn korean_is_stored_and_asked_for_as_it_always_was() {
    for (text, best, added, query) in KOREAN {
        let analysis = analyze(text);
        assert_eq!(analysis.best.as_str(), best, "the best reading of {text}");
        assert_eq!(
            analysis.added.as_str(),
            added,
            "what the next adds to {text}"
        );
        assert_eq!(tsquery(text).as_deref(), query, "the query {text}");
    }
}

#[test]
fn particles_and_endings_are_not_asked_for() {
    let noun = tsquery("보고서");
    for form in [
        "보고서를",
        "보고서가",
        "보고서는",
        "보고서에서",
        "보고서의",
        "보고서입니다",
    ] {
        assert_eq!(tsquery(form), noun, "{form}");
    }
    let verb = tsquery("배포");
    for form in ["배포합니다", "배포하다", "배포했어요", "배포된"] {
        assert_eq!(tsquery(form), verb, "{form}");
    }
}

#[test]
fn a_compound_is_found_by_its_parts_and_whole() {
    for (query, text) in [
        ("대학교", "서울대학교병원"),
        ("학교", "서울대학교병원"),
        ("병원", "서울대학교병원"),
        ("회의록", "3월 회의록"),
        ("회의", "회의록을 공유"),
        ("카카오톡", "카카오톡으로 공유"),
        ("신청서", "휴가신청서"),
        ("데이터베이스", "데이터베이스마이그레이션"),
    ] {
        assert!(finds(query, text), "{query} finds {text}");
    }
}

#[test]
fn spaced_and_unspaced_words_find_each_other() {
    assert_eq!(tsquery("보고서작성"), tsquery("보고서 작성"));
    for (query, text) in [
        ("보고서작성", "보고서 작성"),
        ("보고서 작성", "보고서작성"),
        ("보고서작성", "보고서를 작성했습니다"),
        ("보고서", "주간 보고서"),
        ("보고서", "주간보고서"),
        ("프로젝트 일정", "프로젝트일정을 공유"),
        ("회의실 예약", "회의실예약"),
        ("고객 문의", "고객문의 답변"),
        ("결제 오류", "결제오류 수정"),
        ("환불 규정", "환불규정을 확인하세요"),
    ] {
        assert!(finds(query, text), "{query} finds {text}");
    }
    assert!(
        !finds("보고서 작성", "회의록 공유"),
        "and not what has neither"
    );
}

#[test]
fn decomposed_hangul_is_composed_hangul() {
    for (text, _, _, _) in KOREAN {
        let decomposed: String = text.nfd().collect();
        assert_eq!(analyze(&decomposed), analyze(text), "{text} in NFD");
        assert_eq!(
            analyze_query(&decomposed),
            analyze_query(text),
            "{text} in NFD"
        );
    }
    let jamo = "\u{1107}\u{1169}\u{1100}\u{1169}\u{1109}\u{1165}";
    assert_eq!(analyze(jamo), analyze("보고서"), "conjoining jamo");
}

#[test]
fn the_next_reading_adds_nouns_and_not_pieces_of_words() {
    for (query, text) in [
        ("협력", "협력사 미팅 일정"),
        ("주간 회의", "주간협력사 회의"),
        ("정산", "출장경비정산서 제출 안내"),
    ] {
        assert!(finds(query, text), "{query} finds {text}");
        assert!(
            !analyze(text).added.is_empty(),
            "by what the next reading adds to {text}"
        );
    }
    for (query, text) in [
        ("가격 인하", "가격을 확인하세요"),
        ("봤다", "주간 보고서를 작성했습니다"),
        ("포", "배포 일정은 다음 주 화요일입니다"),
        ("함", "함수를 호출합니다"),
    ] {
        assert!(!finds(query, text), "{query} misses {text}");
    }
}

#[test]
fn the_next_reading_adds_a_noun_once_and_none_the_best_has_anywhere() {
    let far = format!("협력 {}협력사", "가나다 ".repeat(200));
    for (text, added) in [
        ("협력 2026 협력사", ""),
        ("협력사 1 협력사", "-0 협력"),
        (far.as_str(), ""),
    ] {
        assert_eq!(
            analyze(text).added.as_str(),
            added,
            "what the next reading adds to {text}, whose Korean is in more than one span"
        );
    }
}

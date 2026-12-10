//! Korean as it is stored and asked for. What a text analyzes to is what every stored
//! `tsvector` of [`fvoci_analyzer::ANALYZER_VERSION`] holds: a change to what any text
//! here is stored as is a change of the version (the crate's documentation, "Versions").
//! A query may ask for more than it did, a form the index holds already, without one.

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

const KOREAN: [Golden; 20] = [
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
    // A word the dictionary does not know, read whole before a noun and in pieces it
    // knows alone: typed alone, it asks for itself whole too.
    ("다솜", "다 솜", "-0 다솜", Some("('다솜' | '다' & '솜')")),
    ("다솜 문서", "다솜 문서", "", Some("'다솜' & '문서'")),
    (
        "협력사 미팅 일정",
        "협 력사 미팅 일정",
        "-0 협력",
        Some("('협력사' | '협' & '력사') & '미팅' & '일정'"),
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

/// The dictionary reads a word with the words around it: a word it does not know is one
/// word in one text and pieces it knows in another (`다솜` before `문서`, `다` and `솜`
/// alone, as a word typed alone is read). Typed alone, it finds the texts that hold it
/// either way (28A found `다솜` read so, and the search not finding its own text).
#[test]
fn a_word_the_dictionary_does_not_know_finds_the_texts_that_hold_it_either_way() {
    for (query, text) in [
        ("다솜", "다솜 문서"),
        ("다솜", "다솜의 문서"),
        ("다솜", "다솜"),
        ("다솜 문서", "다솜의 문서"),
        ("다솜 문서", "다솜 문서"),
        ("다빈", "다빈의 문서"),
        ("다빈", "다빈 님이 보낸 메일"),
        ("해솔", "해솔 문서"),
        ("협력사", "협력사 미팅 일정"),
    ] {
        assert!(finds(query, text), "{query} finds {text}");
    }
    assert!(
        !finds("다솜", "문서 보고서"),
        "and not what has neither the word nor its pieces"
    );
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
        ("협력사 2026 협력사는 2026 협력사도", "-0 사"),
    ] {
        let analysis = analyze(text);
        assert_eq!(
            analysis.added.as_str(),
            added,
            "what the next reading adds to {text}, whose Korean is in more than one span"
        );
        let best_set: std::collections::HashSet<&str> = analysis
            .best
            .as_str()
            .split_whitespace()
            .filter(|lex| *lex != "-0")
            .collect();
        let mut seen_added = std::collections::HashSet::new();
        for lex in analysis
            .added
            .as_str()
            .split_whitespace()
            .filter(|lex| *lex != "-0")
        {
            assert!(
                !best_set.contains(lex),
                "{text}: added repeats best lexeme {lex:?}"
            );
            assert!(
                seen_added.insert(lex),
                "{text}: added repeats lexeme {lex:?}"
            );
        }
    }
}

/// 26 Korean prefix/negation/pronoun + noun pairs (R1 P2): the prefixed or negated query
/// matches its own text and never matches the plain noun alone.
pub(super) const PREFIX_AND_NEGATION_PAIRS: [(&str, &str); 26] = [
    ("비공개", "공개"),
    ("불가능", "가능"),
    ("우리나라", "나라"),
    ("비정상", "정상"),
    ("무관심", "관심"),
    ("불일치", "일치"),
    ("비대면", "대면"),
    ("불필요", "필요"),
    ("비공식", "공식"),
    ("불투명", "투명"),
    ("비영리", "영리"),
    ("미완성", "완성"),
    ("부적합", "적합"),
    ("비활성", "활성"),
    ("미확인", "확인"),
    ("무제한", "제한"),
    ("미공개", "공개"),
    ("불완전", "완전"),
    ("무작위", "작위"),
    ("불합격", "합격"),
    ("부정확", "정확"),
    ("미결제", "결제"),
    ("우리말", "말"),
    ("우리집", "집"),
    ("자기소개", "소개"),
    ("신제품", "제품"),
];

#[test]
fn negation_prefixes_and_pronouns_do_not_collapse_into_plain_nouns() {
    for (prefixed, plain) in PREFIX_AND_NEGATION_PAIRS {
        let prefixed_doc = format!("{prefixed} 문서 안내");
        let plain_doc = format!("{plain} 문서 안내");
        assert!(
            finds(prefixed, &prefixed_doc),
            "{prefixed} finds {prefixed_doc}"
        );
        assert!(
            !finds(prefixed, &plain_doc),
            "{prefixed} must not match plain {plain_doc} (tsquery={:?})",
            tsquery(prefixed)
        );
    }
    // Spaced and hyphenated negating prefix keeps the negating prefix too.
    for form in ["비 공개", "비-공개"] {
        assert!(finds(form, "비공개 문서"), "{form} finds 비공개 문서");
        assert!(!finds(form, "공개 문서"), "{form} must not match 공개 문서");
    }
}

/// 20+ compound + particle benchmark (R2-F9): verifies particle-fused compounds such as
/// `협력사는/도/만/이다` keep their parts and remain searchable across all 13 particle forms.
#[test]
fn compounds_with_particles_remain_searchable_across_benchmark_set() {
    const VOWEL_ALL: &[&str] = &[
        "",
        "가",
        "는",
        "를",
        "의",
        "에",
        "에서",
        "로",
        "도",
        "만",
        "이다",
        "입니다",
        "와",
    ];
    const VOWEL_NO_NEUN: &[&str] = &[
        "",
        "가",
        "를",
        "의",
        "에",
        "에서",
        "로",
        "도",
        "이다",
        "입니다",
        "와",
    ];
    const VOWEL_NO_ESEO: &[&str] = &[
        "",
        "가",
        "를",
        "의",
        "에",
        "로",
        "도",
        "이다",
        "입니다",
        "와",
    ];
    const VOWEL_SHORT: &[&str] = &["", "가", "를", "의", "로", "도", "이다", "입니다", "와"];
    const CONSONANT_ALL: &[&str] = &[
        "",
        "이",
        "은",
        "을",
        "의",
        "에",
        "에서",
        "으로",
        "도",
        "만",
        "이다",
        "입니다",
        "과",
    ];
    for particle in VOWEL_ALL {
        let text = format!("협력사{particle} 미팅 일정");
        assert!(finds("협력사", &text), "협력사 must find {text}");
        assert!(finds("협력", &text), "협력 must find {text}");
    }
    let benchmark: [(&str, &[&str]); 22] = [
        ("협력사", VOWEL_ALL),
        ("발행사", VOWEL_ALL),
        ("공급사", VOWEL_ALL),
        ("보고서", VOWEL_ALL),
        ("신청서", VOWEL_ALL),
        ("확인서", VOWEL_ALL),
        ("설명서", VOWEL_ALL),
        ("계획서", VOWEL_ALL),
        ("제안서", VOWEL_ALL),
        ("명세서", VOWEL_ALL),
        ("회의록", CONSONANT_ALL),
        ("연구실", CONSONANT_ALL),
        ("대학교", VOWEL_ALL),
        ("제조사", VOWEL_ALL),
        ("대행사", VOWEL_ALL),
        ("개발사", VOWEL_NO_NEUN),
        ("운영사", VOWEL_NO_ESEO),
        ("유통사", VOWEL_NO_NEUN),
        ("운용사", VOWEL_NO_NEUN),
        ("투자사", VOWEL_NO_NEUN),
        ("고객사", VOWEL_SHORT),
        ("파트너사", VOWEL_NO_NEUN),
    ];
    for (compound, particles) in benchmark {
        for particle in particles {
            let doc = format!("{compound}{particle} 관련 문서");
            assert!(
                finds(compound, &doc),
                "{compound} must find {doc} (tsquery={:?}, analysis={:?})",
                tsquery(compound),
                analyze(&doc)
            );
        }
    }
}

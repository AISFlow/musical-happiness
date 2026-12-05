//! Korean beside English, numbers, DOIs, versions, identifiers in code and the names of
//! files, and other scripts. Pinned as `golden` is, for the same reason.

use fvoci_analyzer::analyze;

use super::{finds, tsquery};

type Golden = (&'static str, &'static str, Option<&'static str>);

const MIXED: [Golden; 11] = [
    (
        "fvoci의 v1.2.3 릴리스노트.pdf를 확인하세요",
        "fvoci v 1 2 3 v1 릴리스 노트 노 트 pdf 확인 확 인하",
        Some("'fvoci' & ('v' <-> '1' <-> '2' <-> '3') & '릴리스' & '노트' & 'pdf' & '확인'"),
    ),
    (
        "DOI 10.1000/xyz123 논문 참고",
        "doi 10 1000 xyz 123 xyz123 논문 참고 참",
        Some("'doi' & ('10' <-> '1000' <-> 'xyz' <-> '123') & '논문' & '참고'"),
    ),
    (
        "getUserName 함수를 호출",
        "get user name getusername 함수 호출 함 수",
        Some("('getusername' | 'get' <-> 'user' <-> 'name') & '함수' & '호출'"),
    ),
    (
        "get_user_name()",
        "get user name getusername",
        Some("('getusername' | 'get' <-> 'user' <-> 'name')"),
    ),
    (
        "README.md를 읽어 보세요",
        "readme md 읽 보세",
        Some("('readme' <-> 'md') & '읽'"),
    ),
    (
        "report_final-v2.docx 첨부",
        "report final v 2 docx reportfinalv2 첨부 첨 부",
        Some("('report' <-> 'final' <-> 'v' <-> '2' <-> 'docx') & '첨부'"),
    ),
    (
        "C++와 Rust 2024 edition",
        "c rust 2024 edition",
        Some("'c' & 'rust' & '2024' & 'edition'"),
    ),
    (
        "東京都の天気",
        "東 京 都 の 天 気 東京都の天気",
        Some("('東京都の天気' | '東' <-> '京' <-> '都' <-> 'の' <-> '天' <-> '気')"),
    ),
    ("Привет мир", "привет мир", Some("'привет' & 'мир'")),
    ("ÉCOLE Ｆｖｏｃｉ", "école fvoci", Some("'école' & 'fvoci'")),
    (
        "user@example.com 으로 메일",
        "user example com 메일 메 일",
        Some("('user' <-> 'example' <-> 'com') & '메일'"),
    ),
];

#[test]
fn mixed_text_is_stored_and_asked_for_as_it_always_was() {
    for (text, lexemes, query) in MIXED {
        assert_eq!(analyze(text).as_str(), lexemes, "the lexemes of {text}");
        assert_eq!(tsquery(text).as_deref(), query, "the query {text}");
    }
}

#[test]
fn versions_dois_identifiers_and_files_are_found_by_what_people_type() {
    let release = "fvoci v1.2.3 릴리스노트.pdf";
    for query in [
        "v1.2.3",
        "1.2.3",
        "릴리스노트",
        "릴리스 노트",
        "pdf",
        "노트.pdf",
    ] {
        assert!(finds(query, release), "{query} finds {release}");
    }
    assert!(
        !finds("1.3.2", release),
        "the numbers of a version in their order"
    );
    let paper = "DOI 10.1000/xyz123 논문";
    for query in ["10.1000/xyz123", "xyz123", "doi:10.1000/xyz123"] {
        assert!(finds(query, paper), "{query} finds {paper}");
    }
    for text in [
        "getUserName()",
        "get_user_name",
        "get-user-name",
        "GetUserName",
    ] {
        for query in ["getUserName", "getusername", "get_user_name", "user name"] {
            assert!(finds(query, text), "{query} finds {text}");
        }
    }
    let file = "첨부: report_final-v2.docx";
    for query in ["report_final-v2.docx", "report final", "docx", "v2"] {
        assert!(finds(query, file), "{query} finds {file}");
    }
}

#[test]
fn a_particle_on_a_foreign_word_is_not_asked_for() {
    assert_eq!(tsquery("fvoci의 문서"), tsquery("fvoci 문서"));
    assert_eq!(tsquery("README.md를"), tsquery("README.md"));
    assert_eq!(tsquery("v2에서"), tsquery("v2"));
}

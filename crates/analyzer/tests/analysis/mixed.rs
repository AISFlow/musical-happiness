//! Korean beside English, numbers, DOIs, versions, identifiers in code and the names of
//! files, and other scripts. Pinned as `golden` is, for the same reason.

use fvoci_analyzer::{analyze, analyze_query};

use super::{finds, tsquery};

type Golden = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

const MIXED: [Golden; 11] = [
    (
        "fvoci의 v1.2.3 릴리스노트.pdf를 확인하세요",
        "fvoci v 1 2 3 -0 v1 2 3 릴리스 노트 pdf 확인",
        "",
        Some(
            "'fvoci' & ('v1' <-> '2' <-> '3' | 'v' <-> '1' <-> '2' <-> '3') & '릴리스' & '노트' & 'pdf' & '확인'",
        ),
    ),
    (
        "DOI 10.1000/xyz123 논문 참고",
        "doi 10 1000 xyz 123 -0 10 1000 xyz123 논문 참고",
        "",
        Some(
            "'doi' & ('10' <-> '1000' <-> 'xyz123' | '10' <-> '1000' <-> 'xyz' <-> '123') & '논문' & '참고'",
        ),
    ),
    (
        "getUserName 함수를 호출",
        "get user name -0 getusername 함수 호출",
        "",
        Some("('getusername' | 'get' <-> 'user' <-> 'name') & '함수' & '호출'"),
    ),
    (
        "get_user_name()",
        "get user name -0 getusername",
        "",
        Some("('getusername' | 'get' <-> 'user' <-> 'name')"),
    ),
    (
        "README.md를 읽어 보세요",
        "readme md 읽",
        "-0 보세",
        Some("('readme' <-> 'md') & '읽'"),
    ),
    (
        "report_final-v2.docx 첨부",
        "report final v 2 docx -0 reportfinalv2 docx 첨부",
        "",
        Some(
            "('reportfinalv2' <-> 'docx' | 'report' <-> 'final' <-> 'v' <-> '2' <-> 'docx') & '첨부'",
        ),
    ),
    (
        "C++와 Rust 2024 edition",
        "c rust 2024 edition",
        "",
        Some("'c' & 'rust' & '2024' & 'edition'"),
    ),
    (
        "東京都の天気",
        "東 京 都 の 天 気 -0 東京都の天気",
        "",
        Some("('東京都の天気' | '東' <-> '京' <-> '都' <-> 'の' <-> '天' <-> '気')"),
    ),
    ("Привет мир", "привет мир", "", Some("'привет' & 'мир'")),
    (
        "ÉCOLE Ｆｖｏｃｉ",
        "école fvoci",
        "",
        Some("'école' & 'fvoci'"),
    ),
    (
        "user@example.com 으로 메일",
        "user example com 메일",
        "",
        Some("('user' <-> 'example' <-> 'com') & '메일'"),
    ),
];

#[test]
fn mixed_text_is_stored_and_asked_for_as_it_always_was() {
    for (text, best, added, query) in MIXED {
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

/// The spellings of one file name, and the file in a folder. Every spelling finds every
/// other and the file in the folder; the folder asked for finds only a file in it.
pub(super) const FILE_SPELLINGS: [&str; 4] = [
    "getUserName.md",
    "getusername.md",
    "get_user_name.md",
    "GetUserName.MD",
];
pub(super) const FILE_IN_FOLDER: &str = "src/getUserName.md";

/// Whether the query `query` should find the text `text` of the spellings above.
pub(super) fn file_is_found(query: &str, text: &str) -> bool {
    query != FILE_IN_FOLDER || text == FILE_IN_FOLDER
}

#[test]
fn every_spelling_of_an_identifier_in_a_file_name_finds_every_other() {
    let all = || FILE_SPELLINGS.into_iter().chain([FILE_IN_FOLDER]);
    for query in all() {
        for text in all() {
            assert_eq!(
                finds(query, text),
                file_is_found(query, text),
                "{query} against {text}"
            );
        }
    }
}

/// Width forms with a mark after them, and what they stand for, composed.
pub(super) const WIDTH_FORMS: [(&str, &str); 4] = [
    ("\u{FF25}\u{0301}cole", "École"),
    ("ｶﾞｲﾄﾞ", "ガイド"),
    ("ﾊﾟﾝ", "パン"),
    ("ＡＢＣ１２３", "ABC123"),
];

#[test]
fn a_width_form_with_a_mark_is_the_letter_it_stands_for() {
    for (form, letters) in WIDTH_FORMS {
        assert_eq!(analyze(form), analyze(letters), "{form}");
        assert_eq!(analyze_query(form), analyze_query(letters), "{form}");
    }
}

/// Ideographs past the basic plane, of Extensions B, G and H, and parts of them that are
/// in the text and one that is not.
pub(super) const IDEOGRAPHS: &str = "𠀀𠀁𠀂 𰀀𰀁 𱍐𱍑";
pub(super) const IN_IDEOGRAPHS: [&str; 5] = ["𠀁", "𠀀𠀁", "𰀁", "𰀀𰀁", "𱍑"];
pub(super) const NOT_IN_IDEOGRAPHS: &str = "𰀂";

#[test]
fn an_ideograph_past_the_basic_plane_is_found_by_itself() {
    for query in IN_IDEOGRAPHS {
        assert!(finds(query, IDEOGRAPHS), "{query} finds {IDEOGRAPHS}");
    }
    assert!(!finds(NOT_IN_IDEOGRAPHS, IDEOGRAPHS));
}

/// A path that is not there: the end of one layout of `getUserName.md` and the start of
/// the other (`md`, then `getusername md`) are not next to each other.
pub(super) const FALSE_PATH: &str = "md/getusername.md";

#[test]
fn a_phrase_does_not_run_from_one_layout_of_a_token_into_the_other() {
    for text in FILE_SPELLINGS.into_iter().chain([FILE_IN_FOLDER]) {
        assert!(!finds(FALSE_PATH, text), "{FALSE_PATH} misses {text}");
    }
    assert!(!finds("name.getusername", "getUserName"), "nor of one word");
    assert!(
        finds(FALSE_PATH, "see md/getUserName.md"),
        "the path itself is found"
    );
}

/// Numbers in the decimal digits of other scripts, and in ASCII digits.
pub(super) const DIGITS: [(&str, &str); 4] = [
    ("٢٠٢٦", "2026"),
    ("۲۰۲۶", "2026"),
    ("२०२६년 보고서", "2026년 보고서"),
    ("v٢.٠.١", "v2.0.1"),
];

#[test]
fn a_number_in_the_digits_of_any_script_is_found_by_ascii_digits() {
    for (digits, ascii) in DIGITS {
        assert_eq!(analyze(digits), analyze(ascii), "{digits}");
        assert_eq!(analyze_query(digits), analyze_query(ascii), "{digits}");
        assert!(
            finds(digits, ascii) && finds(ascii, digits),
            "{digits} and {ascii}"
        );
    }
}

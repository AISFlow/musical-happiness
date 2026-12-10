use super::{CITEKEY_MAX_CHARS, Citekey};
use crate::dav::library_item::LibraryAuthor;

fn person(family: &str, given: &str) -> LibraryAuthor {
    LibraryAuthor {
        family: Some(family.to_owned()),
        given: Some(given.to_owned()),
        literal: None,
    }
}

#[test]
fn a_key_is_held_to_what_latex_and_pandoc_read_as_a_key() {
    for good in [
        "kim2026attention",
        "kim2026attention-b",
        "a",
        "_x",
        "Doe:1999.a+b-c",
        "9",
    ] {
        assert!(good.parse::<Citekey>().is_ok(), "{good}");
    }
    let long = "a".repeat(CITEKEY_MAX_CHARS + 1);
    for bad in [
        "",
        "-kim",
        "kim-",
        "kim.",
        "kim}",
        "kim{x",
        "kim\\cite",
        "kim%",
        "kim,lee",
        "kim lee",
        "김2026",
        "kim#1",
        "kim~",
        "a$b",
        long.as_str(),
    ] {
        assert!(bad.parse::<Citekey>().is_err(), "{bad:?}");
    }
}

#[test]
fn a_generated_key_is_family_year_and_the_first_word_that_says_something() {
    let authors = [person("Kim", "Minji"), person("Lee", "Jun")];
    let key = Citekey::generate(Some(&authors), Some(2026), Some("The Attention of Models"));
    assert_eq!(key.as_str(), "kim2026attention");

    let accents = [person("Müller-Lüdenscheidt", "Ö")];
    let key = Citekey::generate(Some(&accents), Some(1999), Some("Über Graphen"));
    assert_eq!(key.as_str(), "mullerludenscheidt1999uber");

    let nothing = Citekey::generate(None, None, None);
    assert_eq!(nothing.as_str(), "anonnd");
}

#[test]
fn hangul_names_and_titles_are_romanized_family_names_as_their_bearers_write_them() {
    let korean = [person("김", "민지")];
    let key = Citekey::generate(Some(&korean), Some(2026), Some("주의 집중 메커니즘"));
    assert_eq!(key.as_str(), "kim2026juui");

    let whole = [LibraryAuthor {
        family: None,
        given: None,
        literal: Some("한국 정보 연구원".to_owned()),
    }];
    let key = Citekey::generate(Some(&whole), Some(2024), Some("보고서"));
    assert_eq!(key.as_str(), "yeonguwon2024bogoseo");

    let han = [person("王", "小明")];
    let key = Citekey::generate(Some(&han), Some(2020), Some("深度学习"));
    assert_eq!(
        key.as_str(),
        "anon2020",
        "what is not romanized is left out"
    );
}

#[test]
fn every_generated_and_suffixed_key_is_a_key() {
    let titles = [
        "",
        "!!!",
        "a-b/c d",
        "The of and",
        "Ünïcödé ✓ 标题 タイトル",
    ];
    for title in titles {
        let key = Citekey::generate(None, Some(-5), Some(title));
        assert!(key.as_str().parse::<Citekey>().is_ok(), "{key:?}");
        for attempt in [1, 25, 26, 701] {
            let next = key.candidate(attempt).expect("within the suffixes");
            assert!(next.as_str().parse::<Citekey>().is_ok(), "{next:?}");
        }
    }
}

#[test]
fn candidates_run_b_to_z_then_two_letters_and_fit_the_bound() {
    let base: Citekey = "kim2026attention".parse().expect("a key");
    let names: Vec<String> = [0, 1, 2, 25, 26, 27, 701]
        .iter()
        .map(|n| base.candidate(*n).expect("a candidate").as_str().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "kim2026attention",
            "kim2026attention-b",
            "kim2026attention-c",
            "kim2026attention-z",
            "kim2026attention-aa",
            "kim2026attention-ab",
            "kim2026attention-zz",
        ]
    );
    assert_eq!(base.candidate(702), None);

    let long: Citekey = format!("{}.x", "a".repeat(CITEKEY_MAX_CHARS - 2))
        .parse()
        .expect("a key");
    let cut = long.candidate(30).expect("a candidate");
    assert!(cut.as_str().len() <= CITEKEY_MAX_CHARS, "{cut:?}");
    assert!(cut.as_str().parse::<Citekey>().is_ok(), "{cut:?}");
}

#[test]
fn keys_of_one_fold_are_one_key() {
    let upper: Citekey = "Kim2026".parse().expect("a key");
    let lower: Citekey = "kim2026".parse().expect("a key");
    assert_eq!(upper.folded(), lower.folded());
    assert_ne!(upper, lower);
}

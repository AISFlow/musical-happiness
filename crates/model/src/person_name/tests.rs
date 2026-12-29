use super::*;

fn named(first: &str, last: &str, latin: (&str, &str), custom: &str) -> PersonName {
    PersonName {
        first_name: first.to_owned(),
        last_name: last.to_owned(),
        latin_first_name: latin.0.to_owned(),
        latin_last_name: latin.1.to_owned(),
        custom_name: custom.to_owned(),
        ..PersonName::default()
    }
}

/// Each choice is taken when it is there, and the next one down when it is not;
/// the handle, last, is shown as no name.
#[test]
fn the_choice_goes_down_the_list_when_it_is_empty() {
    let full = named("영환", "김", ("Younghwan", "Kim"), "YH");
    let cases = [
        (NameShown::Name, &full, "김영환"),
        (NameShown::LatinName, &full, "Younghwan Kim"),
        (NameShown::CustomName, &full, "YH"),
        (NameShown::Username, &full, ""),
        (
            NameShown::Name,
            &named("", "", ("Younghwan", "Kim"), "YH"),
            "Younghwan Kim",
        ),
        (NameShown::Name, &named("", " ", ("", ""), "YH"), "YH"),
        (NameShown::Name, &named("", "", ("", ""), ""), ""),
        (
            NameShown::LatinName,
            &named("영환", "김", ("", ""), "YH"),
            "YH",
        ),
        (NameShown::LatinName, &named("영환", "김", ("", ""), ""), ""),
        (
            NameShown::CustomName,
            &named("영환", "김", ("Y", "K"), ""),
            "",
        ),
    ];
    for (shown, name, want) in cases {
        let name = PersonName {
            name_shown: shown,
            ..name.clone()
        };
        assert_eq!(name.shown(), want, "{name:?}");
    }
}

/// East Asian names are joined family name first; any other letter makes it the
/// given name, a space and the family name.
#[test]
fn the_script_decides_the_order_of_the_parts() {
    let cases = [
        ("영환", "김", "김영환"),
        ("太郎", "山田", "山田太郎"),
        ("たろう", "やまだ", "やまだたろう"),
        ("Ana", "Lima", "Ana Lima"),
        ("Younghwan", "김", "Younghwan 김"),
        ("영환", "Kim", "영환 Kim"),
        ("영환", "", "영환"),
        ("", "김", "김"),
        ("𠀋", "김", "김𠀋"),
    ];
    for (first, last, want) in cases {
        assert_eq!(named(first, last, ("", ""), "").full_name(), want);
    }
}

#[test]
fn a_change_is_read_from_its_members_and_refused_whole() {
    let members: JsonMap = serde_json::from_value(serde_json::json!({
        "firstName": " 영환 ", "lastName": null, "nameShown": "latin_name",
        "title": "dr", "credentials": ["phd", "kr_attorney"],
    }))
    .expect("an object");
    let change = PersonNameChange::from_members(&members).expect("taken");
    assert_eq!(change.first_name.as_deref(), Some("영환"));
    assert_eq!(change.last_name.as_deref(), Some(""));
    assert_eq!(change.name_shown, Some(NameShown::LatinName));
    assert_eq!(change.title, Some(Some(Title::Dr)));
    assert_eq!(
        change.credentials,
        Some(vec![Credential::Phd, Credential::KrAttorney])
    );

    let members: JsonMap = serde_json::from_value(serde_json::json!({
        "title": "sir", "credentials": ["phd", "phd", "esq"], "nameShown": 3,
        "displayName": "x", "latinLastName": "a\u{202E}b",
    }))
    .expect("an object");
    let refused = PersonNameChange::from_members(&members).expect_err("refused");
    let pointers: Vec<&str> = refused.iter().map(|r| r.pointer.as_str()).collect();
    assert_eq!(
        pointers,
        [
            "/credentials/1",
            "/credentials/2",
            "/displayName",
            "/latinLastName",
            "/nameShown",
            "/title"
        ]
    );
}

#[test]
fn more_than_three_credentials_are_refused() {
    let members: JsonMap = serde_json::from_value(serde_json::json!({
        "credentials": ["phd", "md", "mba", "ms"],
    }))
    .expect("an object");
    let refused = PersonNameChange::from_members(&members).expect_err("refused");
    let reasons: Vec<RefusalReason> = refused.iter().map(|r| r.reason).collect();
    assert_eq!(reasons, [RefusalReason::TooLong]);
}

#[test]
fn credentials_are_stored_by_their_codes_in_order() {
    let name = PersonName {
        credentials: vec![Credential::Mba, Credential::Phd],
        ..PersonName::default()
    };
    assert_eq!(name.stored_credentials(), "mba phd");
    assert_eq!(
        PersonName::credentials_from_stored("mba phd later"),
        name.credentials
    );
}

#[test]
fn a_person_is_found_by_every_part_of_their_name() {
    let name = named("영환", "김", ("Younghwan", "Kim"), "YH");
    for wanted in [
        "김영환",
        "영환",
        "younghwan kim",
        "kim younghwan",
        "yh",
        "김 영환",
    ] {
        assert!(name.contains(wanted), "{wanted}");
    }
    assert!(!name.contains("lee"));
}

#[test]
fn a_null_choice_leaves_it_and_a_filler_is_no_name() {
    let members: JsonMap =
        serde_json::from_value(serde_json::json!({ "nameShown": null })).expect("an object");
    let change = PersonNameChange::from_members(&members).expect("taken");
    assert!(change.is_empty(), "null leaves the choice as it is");

    // The Hangul fillers and the blank Braille pattern show nothing, the grapheme
    // joiner, the Mongolian vowel separator and the Arabic letter mark neither, or
    // turn the text: refused like U+200B.
    for filler in [
        '\u{115F}', '\u{1160}', '\u{3164}', '\u{FFA0}', '\u{2800}', '\u{034F}', '\u{180E}',
        '\u{061C}',
    ] {
        let members: JsonMap =
            serde_json::from_value(serde_json::json!({ "firstName": filler.to_string() }))
                .expect("an object");
        let refused = PersonNameChange::from_members(&members).expect_err("refused");
        let pointers: Vec<&str> = refused.iter().map(|r| r.pointer.as_str()).collect();
        assert_eq!(pointers, ["/firstName"], "U+{:04X}", u32::from(filler));
    }
}

#[test]
fn a_provider_shows_its_whole_name_unless_both_parts_came() {
    let both = PersonName::from_provider(Some("Ana Lima"), Some("Ana"), Some("Lima"));
    assert_eq!(
        (both.name_shown, both.shown().as_str()),
        (NameShown::Name, "Ana Lima")
    );
    let half = PersonName::from_provider(Some("Ana Lima"), Some("Ana"), None);
    assert_eq!(
        (
            half.name_shown,
            half.first_name.as_str(),
            half.shown().as_str()
        ),
        (NameShown::CustomName, "Ana", "Ana Lima")
    );
    let refused = PersonName::from_provider(None, Some("Ana"), Some("Li\u{202E}ma"));
    assert_eq!(refused.name_shown, NameShown::CustomName);
    assert_eq!(refused.shown(), "", "nothing whole to show: the handle");
}

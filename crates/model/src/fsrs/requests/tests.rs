use super::*;

#[test]
fn create_rejects_cloze_index_absent_from_front() {
    let bad = CreateFsrsCard {
        deck_container_id: None,
        card_kind: FsrsCardKind::Cloze,
        front: "Cells make {{c1::ATP}}.".to_owned(),
        back: String::new(),
        cloze_index: Some(3),
        tags: Vec::new(),
        source: None,
    };
    let refused = bad.check_request().expect_err("c3 is not in front");
    let text = format!("{refused:?}");
    assert!(text.contains("clozeIndex"), "{text}");

    let good = CreateFsrsCard {
        cloze_index: Some(1),
        ..bad
    };
    assert!(good.check_request().is_ok());
}

#[test]
fn patch_rejects_mismatched_effective_front_and_cloze_index() {
    let front_c1 = "Cells make {{c1::ATP}}.";
    let front_c1_c2 = "Cells make {{c1::ATP}} in {{c2::mitochondria}}.";

    let bad_index_only = PatchFsrsCard {
        cloze_index: Some(3),
        ..PatchFsrsCard::default()
    };
    assert!(
        bad_index_only
            .check_request(FsrsCardKind::Cloze, front_c1, 1)
            .is_err()
    );

    let bad_front_drops_active = PatchFsrsCard {
        front: Some(front_c1.to_owned()),
        ..PatchFsrsCard::default()
    };
    assert!(
        bad_front_drops_active
            .check_request(FsrsCardKind::Cloze, front_c1_c2, 2)
            .is_err()
    );

    let bad_both = PatchFsrsCard {
        front: Some(front_c1.to_owned()),
        cloze_index: Some(3),
        ..PatchFsrsCard::default()
    };
    assert!(
        bad_both
            .check_request(FsrsCardKind::Cloze, front_c1_c2, 2)
            .is_err()
    );

    let ok_both_switch = PatchFsrsCard {
        front: Some(front_c1.to_owned()),
        cloze_index: Some(1),
        ..PatchFsrsCard::default()
    };
    assert!(
        ok_both_switch
            .check_request(FsrsCardKind::Cloze, front_c1_c2, 2)
            .is_ok()
    );
}

#[test]
fn check_cloze_front_and_index_rejects_empty_front() {
    for empty in ["", "   \t\n "] {
        let refused = check_cloze_front_and_index(FsrsCardKind::Cloze, empty, 1)
            .expect_err("empty cloze front must fail");
        let text = format!("{refused:?}");
        assert!(text.contains("front"), "{text}");
    }
    assert!(check_cloze_front_and_index(FsrsCardKind::Qa, "", 1).is_ok());
}

#[test]
fn tags_disallow_internal_whitespace_for_lossless_anki_round_trip() {
    let create = CreateFsrsCard {
        deck_container_id: None,
        card_kind: FsrsCardKind::Qa,
        front: "Question".to_owned(),
        back: "Answer".to_owned(),
        cloze_index: None,
        tags: vec!["linear algebra".to_owned()],
        source: None,
    };
    let refused = create
        .check_request()
        .expect_err("tag with space must be refused");
    assert!(format!("{refused:?}").contains("tags"), "{refused:?}");

    let patch = PatchFsrsCard {
        tags: Some(vec!["ok".to_owned(), "bad\ttag".to_owned()]),
        ..PatchFsrsCard::default()
    };
    assert!(patch.check_request(FsrsCardKind::Qa, "Q", 1).is_err());

    let trimmed_ok = CreateFsrsCard {
        tags: vec!["  math  ".to_owned(), "linear-algebra".to_owned()],
        ..create
    };
    let checked = trimmed_ok.check_request().expect("valid tags pass");
    assert_eq!(checked.tags, vec!["math", "linear-algebra"]);
}

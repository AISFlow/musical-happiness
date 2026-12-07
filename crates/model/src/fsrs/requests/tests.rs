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

use super::*;

#[test]
fn annotation_position_rejects_non_finite_and_invalid_rotation() {
    assert!(AnnotationRect::try_new([1.0, 2.0, f64::NAN, 4.0]).is_err());
    assert!(AnnotationRect::try_new([1.0, f64::INFINITY, 3.0, 4.0]).is_err());
    let bad_rot: Result<AnnotationPosition, _> =
        serde_json::from_str(r#"{"pageIndex":0,"rects":[[0,0,10,10]],"rotation":45}"#);
    assert!(bad_rot.is_err());
    let good: AnnotationPosition =
        serde_json::from_str(r#"{"pageIndex":2,"rects":[[1.5,2.5,3.5,4.5]],"rotation":90}"#)
            .expect("valid position");
    assert_eq!(good.page_index(), 2);
    assert_eq!(good.rotation(), Some(90));
    assert_eq!(good.rects().len(), 1);
}

#[test]
fn annotation_color_normalizes_and_rejects_invalid_hex() {
    assert_eq!(
        AnnotationColor::parse("#FFD400").expect("hex").as_str(),
        "#ffd400"
    );
    for bad in ["", "#fff", "ffd400", "#gggggg", "#1234567"] {
        assert!(AnnotationColor::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn zotero_version_bounds_fit_postgres_bigint() {
    assert_eq!(ZoteroVersion::try_new(0).expect("0").as_i64(), 0);
    assert!(ZoteroVersion::try_new(u64::MAX).is_err());
    assert!(ZoteroVersion::try_from(-1_i64).is_err());
}

#[test]
fn check_bounds_refuses_nul_bytes_across_items_authors_and_annotations() {
    let batch = LibrarySyncBatch {
        library_id: ZoteroLibraryId::User(1),
        cursor_version: None,
        items: vec![SyncLibraryItemInput {
            item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
            item_version: ZoteroVersion::try_new(1).expect("v1"),
            attachment_key: None,
            title: Some("PDF\0Title".to_owned()),
            authors: Some(vec![LibraryAuthor {
                family: Some("K\0im".to_owned()),
                given: None,
                literal: None,
            }]),
            year: None,
            doi: None,
            venue: None,
            citekey: None,
            collections: Vec::new(),
            tags: Vec::new(),
        }],
        annotations: vec![SyncAnnotationInput {
            annotation_key: ZoteroItemKey::parse("ANNT2345").expect("key"),
            item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
            attachment_key: None,
            annotation_type: AnnotationType::Highlight,
            text: Some("Quote\0here".to_owned()),
            comment: None,
            color: None,
            page_label: None,
            sort_index: None,
            position: AnnotationPosition::try_new(0, Vec::new(), None, None).expect("pos"),
            item_version: ZoteroVersion::try_new(1).expect("v1"),
        }],
        deleted_item_keys: Vec::new(),
        deleted_annotation_keys: Vec::new(),
    };
    let err = batch.check_bounds().expect_err("NUL bytes refused");
    assert!(
        err.iter()
            .all(|r| r.reason == RefusalReason::InvalidCharacters),
        "{err:?}"
    );
    assert_eq!(err.len(), 3);
}

/// One part of an author's name holds at most `LIBRARY_AUTHOR_NAME_MAX_CHARS` characters,
/// counted as characters, not bytes: one name cannot fill a batch.
#[test]
fn check_bounds_holds_each_part_of_an_author_name_to_its_bound() {
    let with_family = |chars: usize| LibrarySyncBatch {
        library_id: ZoteroLibraryId::User(1),
        cursor_version: None,
        items: vec![SyncLibraryItemInput {
            item_key: ZoteroItemKey::parse("ITEM2345").expect("key"),
            item_version: ZoteroVersion::try_new(1).expect("v1"),
            attachment_key: None,
            title: None,
            authors: Some(vec![LibraryAuthor {
                family: Some("김".repeat(chars)),
                given: None,
                literal: None,
            }]),
            year: None,
            doi: None,
            venue: None,
            citekey: None,
            collections: Vec::new(),
            tags: Vec::new(),
        }],
        annotations: Vec::new(),
        deleted_item_keys: Vec::new(),
        deleted_annotation_keys: Vec::new(),
    };
    let at_the_bound = with_family(LIBRARY_AUTHOR_NAME_MAX_CHARS).check_bounds();
    assert!(at_the_bound.is_ok(), "{at_the_bound:?}");
    let over = with_family(LIBRARY_AUTHOR_NAME_MAX_CHARS + 1).check_bounds();
    let err = over.expect_err("a name over the bound is refused");
    assert_eq!(err.len(), 1, "{err:?}");
    assert!(
        err.iter()
            .all(|r| r.reason == RefusalReason::TooLong && r.pointer.ends_with("family")),
        "{err:?}"
    );
}

use super::*;
use crate::refusal::Refusals;

fn pointers(refusals: &Refusals) -> Vec<String> {
    refusals
        .iter()
        .map(|refusal| refusal.pointer.clone())
        .collect()
}

fn entry(title: &str) -> CreateCatalogEntry {
    CreateCatalogEntry {
        title: title.to_owned(),
        ..CreateCatalogEntry::default()
    }
}

#[test]
fn a_category_reads_back_as_it_is_written() {
    for category in CatalogCategory::ALL {
        assert_eq!(category.as_str().parse::<CatalogCategory>(), Ok(category));
    }
    assert!("museum".parse::<CatalogCategory>().is_err());
}

#[test]
fn a_cover_is_known_by_its_magic_numbers_and_svg_by_none() {
    let cases: [(&[u8], Option<CoverImageType>); 7] = [
        (b"\xFF\xD8\xFF\xE0\0\x10JFIF", Some(CoverImageType::Jpeg)),
        (b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", Some(CoverImageType::Png)),
        (b"GIF89a\x01\0\x01\0", Some(CoverImageType::Gif)),
        (b"RIFF\x10\0\0\0WEBPVP8 ", Some(CoverImageType::Webp)),
        (b"\0\0\0\x1cftypavif\0\0", Some(CoverImageType::Avif)),
        (b"<svg xmlns=\"http://www.w3.org/2000/svg\">", None),
        (b"<!DOCTYPE html><script>", None),
    ];
    for (head, want) in cases {
        assert_eq!(CoverImageType::sniff(head), want, "{head:?}");
    }
    assert_eq!(
        CoverImageType::from_content_type("Image/PNG; charset=binary"),
        Some(CoverImageType::Png)
    );
    assert_eq!(CoverImageType::from_content_type("image/svg+xml"), None);
}

#[test]
fn a_google_maps_link_gives_the_place_offline() {
    let mut body = entry("  Mingles  ");
    body.location_text = "https://www.google.com/maps/place/Mingles/@37.5249,127.0405,17z/data=!3d37.5251!4d127.0410".to_owned();
    let draft = body.check().expect("a link with coordinates");
    assert_eq!(draft.title, "Mingles");
    let location = draft.location.expect("coordinates read from the link");
    assert!((location.lat - 37.5251).abs() < 1e-9, "{location:?}");
    assert!((location.lng - 127.0410).abs() < 1e-9, "{location:?}");
    assert_eq!(
        draft.place_name, "Mingles",
        "the link's label names the place"
    );
    assert!(draft.maps_url.starts_with("https://www.google.com/maps/"));
}

#[test]
fn coordinates_and_a_map_link_fill_the_place_or_are_refused() {
    let mut pasted = entry("Pier");
    pasted.location_text = "36.1069, -112.1129".to_owned();
    let at = pasted
        .check()
        .expect("decimal pair")
        .location
        .expect("place");
    assert!((at.lat - 36.1069).abs() < 1e-9 && (at.lng + 112.1129).abs() < 1e-9);

    let mut linked = entry("Cafe");
    linked.maps_url = "https://maps.apple.com/?ll=37.5665,126.9780&q=City+Hall".to_owned();
    assert!(linked.check().expect("apple link").location.is_some());

    let mut nowhere = entry("Book");
    nowhere.location_text = "somewhere nice".to_owned();
    assert_eq!(pointers(&nowhere.check().unwrap_err()), ["/locationText"]);

    let mut both = entry("Both");
    both.location_text = "1, 2".to_owned();
    both.lat = Some(1.0);
    both.lng = Some(2.0);
    assert_eq!(pointers(&both.check().unwrap_err()), ["/locationText"]);

    let mut half = entry("Half");
    half.lat = Some(1.0);
    assert_eq!(pointers(&half.check().unwrap_err()), ["/lat"]);

    let mut far = entry("Far");
    far.lat = Some(91.0);
    far.lng = Some(181.0);
    assert_eq!(pointers(&far.check().unwrap_err()), ["/lat", "/lng"]);
}

#[test]
fn an_entry_is_refused_member_by_member() {
    let body = CreateCatalogEntry {
        title: " ".to_owned(),
        rating_half: Some(11),
        one_liner: "x".repeat(301),
        experienced_on: "2026-02-30".to_owned(),
        maps_url: "javascript:alert(1)".to_owned(),
        country_code: "KOR".to_owned(),
        tags: vec!["two words".to_owned()],
        ..CreateCatalogEntry::default()
    };
    assert_eq!(
        pointers(&body.check().unwrap_err()),
        [
            "/title",
            "/ratingHalf",
            "/oneLiner",
            "/experiencedOn",
            "/tags",
            "/mapsUrl",
            "/countryCode"
        ]
    );
}

#[test]
fn tags_lose_their_hash_and_repeats() {
    let mut body = entry("Tags");
    body.tags = ["#date", "date", " brunch ", ""]
        .map(str::to_owned)
        .to_vec();
    body.country_code = "kr".to_owned();
    let draft = body.check().expect("fine tags");
    assert_eq!(draft.tags, ["date", "brunch"]);
    assert_eq!(draft.country_code.as_deref(), Some("KR"));
    body.tags = (0..11).map(|n| format!("t{n}")).collect();
    assert_eq!(pointers(&body.check().unwrap_err()), ["/tags"]);
}

#[test]
fn a_patch_moves_clears_or_keeps_the_place() {
    let moved = PatchCatalogEntry {
        location_text: Some("37.5, 127.0".to_owned()),
        ..PatchCatalogEntry::default()
    };
    assert!(matches!(
        moved.check().expect("moved").location,
        LocationChange::Set(_)
    ));
    let cleared = PatchCatalogEntry {
        lat: Some(None),
        lng: Some(None),
        ..PatchCatalogEntry::default()
    };
    assert_eq!(
        cleared.check().expect("cleared").location,
        LocationChange::Clear
    );
    let kept = PatchCatalogEntry {
        rating_half: Some(None),
        ..PatchCatalogEntry::default()
    };
    let change = kept.check().expect("unrated");
    assert_eq!(change.location, LocationChange::Keep);
    assert_eq!(change.rating_half, Some(None));
    let lopsided = PatchCatalogEntry {
        lat: Some(Some(1.0)),
        lng: Some(None),
        ..PatchCatalogEntry::default()
    };
    assert_eq!(pointers(&lopsided.check().unwrap_err()), ["/lat"]);
}

#[test]
fn a_cursor_reads_back_and_refuses_what_no_page_wrote() {
    let cursor = CatalogEntryCursor {
        experienced_on: "2026-12-01".to_owned(),
        created_at: 1_765_000_000_000,
        id: "01890a5d-ac96-774b-bcce-b302099a8057".to_owned(),
    };
    assert_eq!(cursor.to_string().parse(), Ok(cursor.clone()));
    let undated = CatalogEntryCursor {
        experienced_on: String::new(),
        ..cursor
    };
    assert_eq!(undated.to_string().parse(), Ok(undated));
    for bad in [
        "",
        "-~1",
        "2026-13-01~1~01890a5d-ac96-774b-bcce-b302099a8057",
        "-~x~y",
    ] {
        assert!(bad.parse::<CatalogEntryCursor>().is_err(), "{bad}");
    }
}

#[test]
fn a_lowest_rating_is_stars_in_halves() {
    let cases = [
        ("0.5", Some(1)),
        ("4", Some(8)),
        ("4.0", Some(8)),
        ("4.5", Some(9)),
        ("5", Some(10)),
        ("5.5", None),
        ("0", None),
        ("4.3", None),
        ("10", None),
        ("-1", None),
    ];
    for (text, want) in cases {
        assert_eq!(parse_min_rating(text), want, "{text}");
    }
    assert_eq!(parse_year("2026"), Some(2026));
    assert_eq!(parse_year("26"), None);
    assert_eq!(parse_year("+202"), None);
}

#[test]
fn search_words_are_bounded() {
    let words = search_words("  성수  coffee\u{0}bad ");
    assert_eq!(
        words,
        ["성수"],
        "a word with a control character is no word"
    );
    assert_eq!(search_words(&"w ".repeat(20)).len(), 10);
    assert_eq!(search_words(&"가".repeat(150))[0].chars().count(), 100);
}

#[test]
fn huge_tag_arrays_are_refused_in_constant_time() {
    let mut unique = entry("DoS unique");
    unique.tags = (0..100_000).map(|i| format!("t{i}")).collect();
    let start = std::time::Instant::now();
    assert_eq!(pointers(&unique.check().unwrap_err()), ["/tags"]);
    assert!(
        start.elapsed() < std::time::Duration::from_millis(50),
        "unique tags took {:?}",
        start.elapsed()
    );

    let mut blanks = entry("DoS blanks");
    blanks.tags = vec![String::new(); 100_000];
    let start = std::time::Instant::now();
    assert_eq!(pointers(&blanks.check().unwrap_err()), ["/tags"]);
    assert!(
        start.elapsed() < std::time::Duration::from_millis(50),
        "blank tags took {:?}",
        start.elapsed()
    );
}

#[test]
fn url_labels_strip_nul_and_control_characters_and_normalize_nfc() {
    let mut body = entry("Sanitized");
    body.location_text =
        "https://www.google.com/maps/place/Cafe%CC%81%00Evil%0ALine/@37.5,127.0".to_owned();
    let draft = body.check().expect("sanitized label accepted");
    assert_eq!(draft.place_name, "CaféEvilLine");
    assert!(!draft.place_name.contains('\0'));
    assert!(!draft.place_name.contains('\n'));
}

#[test]
fn patch_preserves_parsed_label_and_maps_url_and_clears_maps_url_on_clear() {
    let url = "https://www.google.com/maps/place/Mingles/@37.5249,127.0405,17z";
    let moved = PatchCatalogEntry {
        location_text: Some(url.to_owned()),
        ..PatchCatalogEntry::default()
    }
    .check()
    .expect("moved via link");
    assert!(matches!(moved.location, LocationChange::Set(_)));
    assert_eq!(moved.maps_url.as_deref(), Some(url));
    assert_eq!(
        moved.place_name,
        PlaceNameChange::FillIfEmpty("Mingles".to_owned())
    );

    let custom_name = PatchCatalogEntry {
        place_name: Some("My Spot".to_owned()),
        location_text: Some(url.to_owned()),
        ..PatchCatalogEntry::default()
    }
    .check()
    .expect("explicit placeName wins over URL label");
    assert_eq!(
        custom_name.place_name,
        PlaceNameChange::Set("My Spot".to_owned())
    );
    assert_eq!(custom_name.maps_url.as_deref(), Some(url));

    let raw_coords = PatchCatalogEntry {
        location_text: Some("37.50, 127.00".to_owned()),
        ..PatchCatalogEntry::default()
    }
    .check()
    .expect("moving via raw coordinates clears stale mapsUrl");
    assert!(matches!(raw_coords.location, LocationChange::Set(_)));
    assert_eq!(raw_coords.place_name, PlaceNameChange::Keep);
    assert_eq!(raw_coords.maps_url.as_deref(), Some(""));

    let cleared_text = PatchCatalogEntry {
        location_text: Some(String::new()),
        ..PatchCatalogEntry::default()
    }
    .check()
    .expect("cleared via empty locationText");
    assert_eq!(cleared_text.location, LocationChange::Clear);
    assert_eq!(cleared_text.maps_url.as_deref(), Some(""));

    let cleared_coords = PatchCatalogEntry {
        lat: Some(None),
        lng: Some(None),
        ..PatchCatalogEntry::default()
    }
    .check()
    .expect("cleared via null coords");
    assert_eq!(cleared_coords.location, LocationChange::Clear);
    assert_eq!(cleared_coords.maps_url.as_deref(), Some(""));
}

#[test]
fn parse_catalog_location_accepts_up_to_2048_chars() {
    let padding = "a".repeat(600);
    let long_url = format!("https://www.google.com/maps/place/{padding}/@37.5249,127.0405,17z");
    assert!(long_url.len() > 500 && long_url.len() <= ENTRY_MAPS_URL_MAX_CHARS);
    let req = ParseCatalogLocation { text: long_url };
    assert!(req.check().is_ok());

    let too_long = ParseCatalogLocation {
        text: "x".repeat(ENTRY_MAPS_URL_MAX_CHARS + 1),
    };
    assert_eq!(pointers(&too_long.check().unwrap_err()), ["/text"]);
}

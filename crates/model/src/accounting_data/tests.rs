//! The checks of the accounting data requests' shapes and bounds.

use super::*;

fn spec() -> AccountingSpec {
    AccountingSpec {
        variables: vec!["v1".to_owned(), "v2".to_owned()],
        curated_view: Some("panel_a".to_owned()),
        period_from: Some("2020".to_owned()),
        period_to: Some("2023".to_owned()),
        ..AccountingSpec::default()
    }
}

/// A change that makes a spec wrong in one member.
type Spoil = fn(&mut AccountingSpec);

#[test]
fn a_spec_is_held_to_its_shape_and_bounds() {
    assert_eq!(spec().check(), Ok(()));
    let cases: [(&str, Spoil); 8] = [
        ("curatedView", |s| s.curated_view = Some("a b".to_owned())),
        ("variables", |s| s.variables.clear()),
        ("variables", |s| s.variables.push("v1".to_owned())),
        ("variables", |s| {
            s.variables = (0..65).map(|n| format!("v{n}")).collect();
        }),
        ("corpCodes", |s| s.corp_codes = vec!["C1".to_owned(); 2]),
        ("periodFrom", |s| s.period_from = Some("20".to_owned())),
        ("periodTo", |s| s.period_to = Some("2019".to_owned())),
        ("periodTo", |s| s.period_to = Some("2023-01".to_owned())),
    ];
    for (field, change) in cases {
        let mut asked = spec();
        change(&mut asked);
        assert_eq!(asked.check().map_err(|e| e.field), Err(field), "{asked:?}");
    }
}

#[test]
fn periods_must_be_calendar_real_dates() {
    for good in ["2024", "2024-02", "2024-02-29", "2026-12-31"] {
        let mut asked = spec();
        asked.period_from = Some(good.to_owned());
        asked.period_to = Some(good.to_owned());
        assert_eq!(asked.check(), Ok(()), "{good}");
    }
    for bad in [
        "0000",
        "0000-01",
        "0000-99-99",
        "2026-00",
        "2026-13",
        "2026-00-45",
        "2026-02-29",
        "2026-02-31",
        "2026-04-31",
    ] {
        let mut asked = spec();
        asked.period_from = Some(bad.to_owned());
        asked.period_to = None;
        assert_eq!(
            asked.check().map_err(|e| e.field),
            Err("periodFrom"),
            "{bad}"
        );
    }
}

#[test]
fn an_extraction_is_a_spec_or_its_text_and_not_both() {
    let of = |spec: Option<AccountingSpec>, text: Option<&str>| AccountingExtraction {
        spec,
        spec_toml: text.map(str::to_owned),
    };
    assert!(of(Some(spec()), None).check().is_ok());
    assert!(of(None, Some("[spec]")).check().is_ok());
    for wrong in [
        of(None, None),
        of(Some(spec()), Some("[spec]")),
        of(None, Some(" ")),
    ] {
        assert!(wrong.check().is_err(), "{wrong:?}");
    }
    let long = "x".repeat(ACCOUNTING_SPEC_TOML_MAX_BYTES + 1);
    assert!(of(None, Some(&long)).check().is_err());
}

#[test]
fn a_preview_asks_one_to_five_hundred_rows() {
    let preview = |limit| AccountingPreviewRequest {
        extraction: AccountingExtraction {
            spec: Some(spec()),
            spec_toml: None,
        },
        limit,
        allow_licensed: false,
    };
    assert!(preview(1).check().is_ok());
    assert!(preview(ACCOUNTING_PREVIEW_MAX_ROWS).check().is_ok());
    for limit in [0, ACCOUNTING_PREVIEW_MAX_ROWS + 1] {
        assert_eq!(preview(limit).check().map_err(|e| e.field), Err("limit"));
    }
}

#[test]
fn a_lineage_names_an_observation_or_raw_bytes_and_not_both() {
    let observation = AccountingLineageRequest {
        table: Some("t".to_owned()),
        obs_id: Some("o-1".to_owned()),
        ..AccountingLineageRequest::default()
    };
    assert!(observation.check().is_ok());
    let raw = AccountingLineageRequest {
        raw_id: Some("raw:demo/r-1".to_owned()),
        locator: Some("/doc/part[2]@12..40".to_owned()),
        resolver: Some("xml_path".to_owned()),
        ..AccountingLineageRequest::default()
    };
    assert!(raw.check().is_ok());
    let both = AccountingLineageRequest {
        raw_id: raw.raw_id.clone(),
        locator: raw.locator.clone(),
        resolver: raw.resolver.clone(),
        ..observation
    };
    assert!(both.check().is_err());
    assert!(AccountingLineageRequest::default().check().is_err());
    let no_resolver = AccountingLineageRequest {
        resolver: None,
        ..raw.clone()
    };
    assert!(no_resolver.check().is_err());
    let control = AccountingLineageRequest {
        locator: Some("a\nb".to_owned()),
        ..raw
    };
    assert_eq!(control.check().map_err(|e| e.field), Err("locator"));
}

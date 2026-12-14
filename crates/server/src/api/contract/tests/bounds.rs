mod pins;

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::document;

const BOUND_KEYS: [&str; 10] = [
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "maxProperties",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "pattern",
];

fn parsed_document() -> Value {
    serde_json::from_str(&document().expect("contract document")).expect("valid JSON")
}

fn values_match(actual: &Value, expected: &Value) -> bool {
    actual == expected
        || matches!(
            (actual.as_f64(), expected.as_f64()),
            (Some(a), Some(b)) if a.total_cmp(&b).is_eq()
        )
}

/// Collects every non-trivial OpenAPI bound under `/components/schemas`.
///
/// Only bare `minimum = 0` without `maximum`/`exclusiveMaximum` is skipped, because `utoipa`
/// emits that automatically for unsigned Rust integers (`u16`/`u32`/`u64`/`usize`).
fn collect_schema_bounds(node: &Value, ptr: &str, out: &mut BTreeMap<String, Value>) {
    match node {
        Value::Object(map) => {
            let is_props = ptr.ends_with("/properties");
            let has_upper = map.contains_key("maximum") || map.contains_key("exclusiveMaximum");
            for (k, v) in map {
                if !is_props && BOUND_KEYS.contains(&k.as_str()) {
                    if k == "minimum" && v.as_f64() == Some(0.0) && !has_upper {
                        continue;
                    }
                    out.insert(format!("{ptr}/{k}"), v.clone());
                } else {
                    collect_schema_bounds(v, &format!("{ptr}/{k}"), out);
                }
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                collect_schema_bounds(item, &format!("{ptr}/{i}"), out);
            }
        }
        _ => {}
    }
}

/// Collects every non-trivial parameter bound across `/paths`.
fn collect_param_bounds(doc: &Value) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for item in doc["paths"].as_object().expect("paths").values() {
        for op in item.as_object().expect("path item").values() {
            let op_id = op["operationId"].as_str().expect("operationId");
            for param in op["parameters"].as_array().into_iter().flatten() {
                let loc = param["in"].as_str().expect("param.in");
                let name = param["name"].as_str().expect("param.name");
                let Some(schema) = param["schema"].as_object() else {
                    continue;
                };
                let has_upper =
                    schema.contains_key("maximum") || schema.contains_key("exclusiveMaximum");
                for (k, v) in schema {
                    if !BOUND_KEYS.contains(&k.as_str())
                        || (k == "minimum" && v.as_f64() == Some(0.0) && !has_upper)
                    {
                        continue;
                    }
                    out.insert(format!("{op_id} [{loc}] {name}/{k}"), v.clone());
                }
            }
        }
    }
    out
}

#[derive(Default)]
pub(super) struct Pins(pub(super) BTreeMap<String, Value>);

impl Pins {
    pub(super) fn exact(&mut self, ptr: impl Into<String>, val: Value) {
        let ptr = ptr.into();
        assert!(self.0.insert(ptr.clone(), val).is_none(), "dup {ptr}");
    }

    pub(super) fn prop(&mut self, schemas: &str, fields: &str, bound: &str, val: &Value) {
        for s in schemas.split_whitespace() {
            for f in fields.split_whitespace() {
                let ptr = format!("/components/schemas/{s}/properties/{f}/{bound}");
                self.exact(ptr, val.clone());
            }
        }
    }

    pub(super) fn max_lens(&mut self, rows: &[(&str, &str, usize)]) {
        for &(s, f, n) in rows {
            self.prop(s, f, "maxLength", &json!(n));
        }
    }

    pub(super) fn str1s(&mut self, rows: &[(&str, &str, usize)]) {
        for &(s, f, n) in rows {
            self.prop(s, f, "minLength", &json!(1));
            self.prop(s, f, "maxLength", &json!(n));
        }
    }

    pub(super) fn max_items(&mut self, rows: &[(&str, &str, usize)]) {
        for &(s, f, n) in rows {
            self.prop(s, f, "maxItems", &json!(n));
        }
    }

    pub(super) fn items1(&mut self, rows: &[(&str, &str, usize)]) {
        for &(s, f, n) in rows {
            self.prop(s, f, "minItems", &json!(1));
            self.prop(s, f, "maxItems", &json!(n));
        }
    }

    pub(super) fn item_max(&mut self, schemas: &str, field: &str, n: usize) {
        for s in schemas.split_whitespace() {
            let ptr = format!("/components/schemas/{s}/properties/{field}/items/maxLength");
            self.exact(ptr, json!(n));
        }
    }

    pub(super) fn range(
        &mut self,
        schemas: &str,
        fields: &str,
        min: impl Into<Value>,
        max: impl Into<Value>,
    ) {
        self.prop(schemas, fields, "minimum", &min.into());
        self.prop(schemas, fields, "maximum", &max.into());
    }

    pub(super) fn pos_max(&mut self, schemas: &str, field: &str, max: f64) {
        self.prop(schemas, field, "exclusiveMinimum", &json!(0));
        self.prop(schemas, field, "maximum", &json!(max));
    }
}

#[test]
fn client_limits_x_values_match_rust_constants() {
    use fvoci_model::{
        ARCHIVE_MAX_ENTRIES, AUTOMATIONS_PER_BOARD, CARD_ORDER_MAX_CHARS, CATEGORY_NAME_MAX_CHARS,
        CONTAINER_DESCRIPTION_MAX_CHARS, CONTAINER_TITLE_MAX_CHARS, ClientLimits,
        EMAIL_LOCAL_PART_MIN_CHARS, FALLBACK_HANDLE, FORM_ANSWER_MAX_CHARS, FORMS_PER_BOARD,
        GRAPH_DEFAULT_LIMIT, GRAPH_LOCAL_MAX_NODES, HANDLE_BASE_MAX_LENGTH, LATEX_MAX_CHARS,
        MAX_CARD_DEPTH, MAX_CONSECUTIVE_IDENTICAL_CHARS, MAXIMUM_EMAIL_BYTES,
        MAXIMUM_PASSWORD_BYTES, PROPERTY_NAME_MAX_CHARS, TWO_CLASS_MINIMUM_PASSWORD_LENGTH, ai,
        board_template as bt, catalog, product_stats as ps,
    };

    let doc = parsed_document();
    let x = &doc["components"]["schemas"]["ClientLimits"]["x-values"];
    let expected = serde_json::to_value(ClientLimits::default()).expect("limits");
    assert_eq!(x, &expected);

    let checks: [(&str, Value); 25] = [
        ("automationsPerBoard", json!(AUTOMATIONS_PER_BOARD)),
        (
            "aiAutofillOfferedOptionsMax",
            json!(ai::AI_AUTOFILL_OFFERED_OPTIONS_MAX),
        ),
        (
            "passwordTwoClassMinLength",
            json!(TWO_CLASS_MINIMUM_PASSWORD_LENGTH),
        ),
        ("passwordMaxBytes", json!(MAXIMUM_PASSWORD_BYTES)),
        ("emailMaxBytes", json!(MAXIMUM_EMAIL_BYTES)),
        (
            "passwordEmailLocalPartMinChars",
            json!(EMAIL_LOCAL_PART_MIN_CHARS),
        ),
        (
            "passwordMaxConsecutiveIdenticalChars",
            json!(MAX_CONSECUTIVE_IDENTICAL_CHARS),
        ),
        ("handleBaseMaxLength", json!(HANDLE_BASE_MAX_LENGTH)),
        ("fallbackHandle", json!(FALLBACK_HANDLE)),
        (
            "catalogCoverMaxBytes",
            json!(catalog::CATALOG_COVER_MAX_BYTES),
        ),
        ("formsPerBoard", json!(FORMS_PER_BOARD)),
        ("formAnswerMaxChars", json!(FORM_ANSWER_MAX_CHARS)),
        ("maxCardDepth", json!(MAX_CARD_DEPTH)),
        ("cardOrderMaxChars", json!(CARD_ORDER_MAX_CHARS)),
        ("graphDefaultLimit", json!(GRAPH_DEFAULT_LIMIT)),
        ("graphLocalMaxNodes", json!(GRAPH_LOCAL_MAX_NODES)),
        ("latexMaxChars", json!(LATEX_MAX_CHARS)),
        (
            "productStatsSuppressionThreshold",
            json!(ps::PRODUCT_STATS_SUPPRESSION_THRESHOLD),
        ),
        ("cardTemplatesPerBoard", json!(bt::CARD_TEMPLATES_PER_BOARD)),
        (
            "cardTemplateBodyMarkdownMaxBytes",
            json!(bt::CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES),
        ),
        ("containerTitleMaxChars", json!(CONTAINER_TITLE_MAX_CHARS)),
        (
            "containerDescriptionMaxChars",
            json!(CONTAINER_DESCRIPTION_MAX_CHARS),
        ),
        ("categoryNameMaxChars", json!(CATEGORY_NAME_MAX_CHARS)),
        ("propertyNameMaxChars", json!(PROPERTY_NAME_MAX_CHARS)),
        ("maxImportEntries", json!(ARCHIVE_MAX_ENTRIES)),
    ];
    assert_eq!(x.as_object().expect("x-values").len(), checks.len());
    for (k, want) in checks {
        assert_eq!(x[k], want, "ClientLimits.x-values.{k}");
    }
}

#[test]
fn every_published_schema_bound_is_pinned_to_its_rust_constant() {
    let doc = parsed_document();
    let mut actual = BTreeMap::new();
    collect_schema_bounds(
        &doc["components"]["schemas"],
        "/components/schemas",
        &mut actual,
    );

    let mut pins = Pins::default();
    pins::pin_all(&mut pins);

    let unpinned: Vec<&String> = actual.keys().filter(|k| !pins.0.contains_key(*k)).collect();
    assert!(
        unpinned.is_empty(),
        "unpinned OpenAPI schema bounds ({}):\n{}",
        unpinned.len(),
        unpinned
            .iter()
            .map(|s| format!("  {s} = {}", actual[*s]))
            .collect::<Vec<_>>()
            .join("\n")
    );
    let stale: Vec<&String> = pins.0.keys().filter(|k| !actual.contains_key(*k)).collect();
    assert!(stale.is_empty(), "stale schema bound pins: {stale:?}");
    for (ptr, expected) in &pins.0 {
        assert!(
            values_match(&actual[ptr], expected),
            "{ptr}: {} != {expected}",
            actual[ptr]
        );
    }
}

fn pin_param(
    expected: &mut BTreeMap<String, Value>,
    ops: &str,
    name: &str,
    bound: &str,
    value: &Value,
) {
    for op in ops.split_whitespace() {
        let key = format!("{op} [query] {name}/{bound}");
        assert!(
            expected.insert(key.clone(), value.clone()).is_none(),
            "dup {key}"
        );
    }
}

fn pin_query_string_and_page_bounds(expected: &mut BTreeMap<String, Value>) {
    use fvoci_model::{goal, journal as jrn, org_members, paper, reader};

    let paged = "getCardActivity getCards getDeletedCards getDeletedContainers \
                 getDeletedDavNodes getDeletedDiaryEntries getDeletedJournalEntries \
                 getDeletedPages getDeletedUnits getNotifications getOrgAudit getOrgMembers \
                 getReferencesTo getSharedBlocks getSharedCards getWorkspaceAudit \
                 listTimeEntries listWebhookDeliveries";
    pin_param(expected, paged, "perPage", "minimum", &json!(1));
    pin_param(
        expected,
        paged,
        "perPage",
        "maximum",
        &json!(crate::app::MAX_PER_PAGE.get()),
    );
    let q_max: [(&str, &str, usize); 8] = [
        ("searchPublicSite", "q", crate::app::SITE_SEARCH_MAX_CHARS),
        (
            "searchReferences",
            "q",
            crate::app::references::MAX_TITLE_TERM_CHARS,
        ),
        (
            "searchLibrarySyncCards searchWorkspaceContent",
            "q",
            crate::search::MAX_TEXT_CHARS,
        ),
        ("listGoals", "q", goal::GOAL_SEARCH_MAX_CHARS),
        (
            "getOrgMembers",
            "q",
            org_members::ORG_MEMBER_SEARCH_MAX_CHARS,
        ),
        (
            "getSharedJournalEntries listJournalEntries",
            "tag",
            jrn::JOURNAL_ENTRY_TAG_MAX_CHARS,
        ),
        (
            "searchLibraryPapers",
            "q",
            paper::PAPER_SEARCH_MAX_QUERY_CHARS,
        ),
        ("listReaderItems", "q", reader::SEARCH_MAX_CHARS),
    ];
    for (ops, name, max) in q_max {
        pin_param(expected, ops, name, "maxLength", &json!(max));
    }
    pin_param(expected, "searchLibraryPapers", "q", "minLength", &json!(1));
}

fn pin_query_limit_bounds(expected: &mut BTreeMap<String, Value>) {
    use fvoci_model::{
        GRAPH_MAX_LIMIT, GraphDepth, catalog, goal, journal as jrn, paper, reader, wiki_seal,
    };

    let lims: [(&str, &str, Value, Value); 11] = [
        (
            "searchPublicSite",
            "limit",
            json!(1),
            json!(crate::app::SITE_SEARCH_MAX_HITS),
        ),
        (
            "searchWorkspaceContent",
            "limit",
            json!(1),
            json!(crate::search::MAX_LIMIT),
        ),
        (
            "listWorkspaceCatalogEntries",
            "limit",
            json!(1),
            json!(catalog::MAX_ENTRY_PAGE),
        ),
        (
            "listGoalCheckins",
            "limit",
            json!(1),
            json!(goal::CHECKIN_PAGE_MAX),
        ),
        (
            "getWorkspaceGraph",
            "depth",
            json!(GraphDepth::One.hops()),
            json!(GraphDepth::Two.hops()),
        ),
        (
            "getWorkspaceGraph",
            "limit",
            json!(1),
            json!(GRAPH_MAX_LIMIT),
        ),
        (
            "getSharedJournalEntries listJournalEntries",
            "limit",
            json!(1),
            json!(jrn::JOURNAL_ENTRIES_MAX_LIMIT),
        ),
        (
            "listJournalEntryRevisionSeals listPageRevisionSeals",
            "limit",
            json!(1),
            json!(wiki_seal::SEAL_LIST_MAX),
        ),
        (
            "listFsrsCards",
            "limit",
            json!(1),
            json!(crate::api::fsrs::FSRS_LIST_MAX_LIMIT),
        ),
        (
            "listReaderItems",
            "limit",
            json!(1),
            json!(reader::MAX_PAGE_ITEMS),
        ),
        (
            "searchLibraryPapers",
            "limit",
            json!(1),
            json!(paper::PAPER_SEARCH_MAX_LIMIT),
        ),
    ];
    for (ops, name, min, max) in lims {
        pin_param(expected, ops, name, "minimum", &min);
        pin_param(expected, ops, name, "maximum", &max);
    }
}

#[test]
fn every_published_query_parameter_bound_is_pinned_to_its_rust_constant() {
    let doc = parsed_document();
    let actual = collect_param_bounds(&doc);
    let mut expected = BTreeMap::new();
    pin_query_string_and_page_bounds(&mut expected);
    pin_query_limit_bounds(&mut expected);

    let unpinned: Vec<&String> = actual
        .keys()
        .filter(|k| !expected.contains_key(*k))
        .collect();
    assert!(
        unpinned.is_empty(),
        "unpinned query param bounds: {unpinned:#?}"
    );
    let stale: Vec<&String> = expected
        .keys()
        .filter(|k| !actual.contains_key(*k))
        .collect();
    assert!(stale.is_empty(), "stale query param bound pins: {stale:#?}");
    for (k, want) in &expected {
        assert!(
            values_match(&actual[k], want),
            "{k}: {} != {want}",
            actual[k]
        );
    }
}

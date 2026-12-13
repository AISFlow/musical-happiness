use serde_json::{Value, json};

use super::document;

fn parsed_document() -> Value {
    serde_json::from_str(&document().expect("contract document")).expect("valid JSON")
}

fn query_param<'a>(doc: &'a Value, op_id: &str, name: &str) -> &'a Value {
    for item in doc["paths"].as_object().expect("paths").values() {
        for op in item.as_object().expect("path item").values() {
            if op["operationId"].as_str() == Some(op_id) {
                return op["parameters"]
                    .as_array()
                    .expect("parameters")
                    .iter()
                    .find(|p| p["in"] == "query" && p["name"] == name)
                    .unwrap_or_else(|| panic!("missing query param {op_id}?{name}"));
            }
        }
    }
    panic!("missing operationId {op_id}");
}

#[test]
fn client_limits_x_values_match_rust_constants() {
    let doc = parsed_document();
    let x_values = &doc["components"]["schemas"]["ClientLimits"]["x-values"];
    let expected = serde_json::to_value(fvoci_model::ClientLimits::default()).expect("limits");
    assert_eq!(x_values, &expected);

    assert_eq!(
        x_values["automationsPerBoard"],
        json!(fvoci_model::AUTOMATIONS_PER_BOARD)
    );
    assert_eq!(
        x_values["aiAutofillOfferedOptionsMax"],
        json!(fvoci_model::ai::AI_AUTOFILL_OFFERED_OPTIONS_MAX)
    );
    assert_eq!(
        x_values["passwordTwoClassMinLength"],
        json!(fvoci_model::TWO_CLASS_MINIMUM_PASSWORD_LENGTH)
    );
    assert_eq!(
        x_values["passwordEmailLocalPartMinChars"],
        json!(fvoci_model::EMAIL_LOCAL_PART_MIN_CHARS)
    );
    assert_eq!(
        x_values["passwordMaxConsecutiveIdenticalChars"],
        json!(fvoci_model::MAX_CONSECUTIVE_IDENTICAL_CHARS)
    );
    assert_eq!(
        x_values["handleBaseMaxLength"],
        json!(fvoci_model::HANDLE_BASE_MAX_LENGTH)
    );
    assert_eq!(
        x_values["fallbackHandle"],
        json!(fvoci_model::FALLBACK_HANDLE)
    );
    assert_eq!(
        x_values["catalogCoverMaxBytes"],
        json!(fvoci_model::catalog::CATALOG_COVER_MAX_BYTES)
    );
    assert_eq!(
        x_values["formsPerBoard"],
        json!(fvoci_model::FORMS_PER_BOARD)
    );
    assert_eq!(
        x_values["formAnswerMaxChars"],
        json!(fvoci_model::FORM_ANSWER_MAX_CHARS)
    );
    assert_eq!(x_values["maxCardDepth"], json!(fvoci_model::MAX_CARD_DEPTH));
    assert_eq!(
        x_values["cardOrderMaxChars"],
        json!(fvoci_model::CARD_ORDER_MAX_CHARS)
    );
    assert_eq!(
        x_values["graphDefaultLimit"],
        json!(fvoci_model::GRAPH_DEFAULT_LIMIT)
    );
    assert_eq!(
        x_values["graphLocalMaxNodes"],
        json!(fvoci_model::GRAPH_LOCAL_MAX_NODES)
    );
    assert_eq!(
        x_values["latexMaxChars"],
        json!(fvoci_model::LATEX_MAX_CHARS)
    );
    assert_eq!(
        x_values["productStatsSuppressionThreshold"],
        json!(fvoci_model::product_stats::PRODUCT_STATS_SUPPRESSION_THRESHOLD)
    );
    assert_eq!(
        x_values["cardTemplatesPerBoard"],
        json!(fvoci_model::board_template::CARD_TEMPLATES_PER_BOARD)
    );
    assert_eq!(
        x_values["containerTitleMaxChars"],
        json!(fvoci_model::CONTAINER_TITLE_MAX_CHARS)
    );
    assert_eq!(
        x_values["containerDescriptionMaxChars"],
        json!(fvoci_model::CONTAINER_DESCRIPTION_MAX_CHARS)
    );
    assert_eq!(
        x_values["categoryNameMaxChars"],
        json!(fvoci_model::CATEGORY_NAME_MAX_CHARS)
    );
    assert_eq!(
        x_values["propertyNameMaxChars"],
        json!(fvoci_model::PROPERTY_NAME_MAX_CHARS)
    );
    assert_eq!(
        x_values["maxImportEntries"],
        json!(fvoci_model::ARCHIVE_MAX_ENTRIES)
    );
}

#[test]
fn published_schema_bounds_match_core_and_workspace_constants() {
    let doc = parsed_document();
    let s = &doc["components"]["schemas"];

    // B3, B4, B5: person name, passwords, names
    assert_eq!(
        s["AccountChange"]["properties"]["credentials"]["maxItems"],
        json!(fvoci_model::MAX_CREDENTIALS)
    );
    assert_eq!(
        s["AccountChange"]["properties"]["firstName"]["maxLength"],
        json!(fvoci_model::NAME_PART_MAX_LENGTH)
    );
    assert_eq!(
        s["RegisterRequest"]["properties"]["password"]["minLength"],
        json!(fvoci_model::MINIMUM_PASSWORD_LENGTH)
    );
    assert_eq!(
        s["RegisterRequest"]["properties"]["password"]["maxLength"],
        json!(fvoci_model::MAXIMUM_PASSWORD_BYTES)
    );
    assert_eq!(
        s["FinishPasswordReset"]["properties"]["password"]["minLength"],
        json!(fvoci_model::MINIMUM_PASSWORD_LENGTH)
    );
    assert_eq!(
        s["NewOrganization"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::ORGANIZATION_NAME_MAX_LENGTH)
    );
    assert_eq!(
        s["WorkspaceName"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::ORGANIZATION_NAME_MAX_LENGTH)
    );
    assert_eq!(
        s["TeamName"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::ORGANIZATION_NAME_MAX_LENGTH)
    );
    assert_eq!(
        s["NewPasskey"]["properties"]["label"]["maxLength"],
        json!(fvoci_model::passkey::PASSKEY_LABEL_MAX_CHARS)
    );

    // B6: catalog
    assert_eq!(
        s["CreateCatalog"]["properties"]["title"]["maxLength"],
        json!(fvoci_model::catalog::CATALOG_TITLE_MAX_CHARS)
    );
    assert_eq!(
        s["CreateCatalogEntry"]["properties"]["tags"]["maxItems"],
        json!(fvoci_model::catalog::ENTRY_MAX_TAGS)
    );
    assert_eq!(
        s["CreateCatalogEntry"]["properties"]["tags"]["items"]["maxLength"],
        json!(fvoci_model::catalog::ENTRY_TAG_MAX_CHARS)
    );
}

#[test]
fn published_schema_bounds_match_board_and_container_constants() {
    let doc = parsed_document();
    let s = &doc["components"]["schemas"];

    // B7, B8, B9, B11, B12, B27: titles, forms, canvas, cards, relations, containers
    assert_eq!(
        s["Block"]["properties"]["title"]["maxLength"],
        json!(fvoci_model::BLOCK_TITLE_MAX_CHARS)
    );
    assert_eq!(
        s["Container"]["properties"]["title"]["maxLength"],
        json!(fvoci_model::CONTAINER_TITLE_MAX_CHARS)
    );
    assert_eq!(
        s["Container"]["properties"]["description"]["maxLength"],
        json!(fvoci_model::CONTAINER_DESCRIPTION_MAX_CHARS)
    );
    assert_eq!(
        s["Container"]["properties"]["cardIdPrefix"]["pattern"],
        json!("^[A-Z][A-Z0-9]{1,7}$")
    );
    assert_eq!(
        s["NewCategory"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::CATEGORY_NAME_MAX_CHARS)
    );
    assert_eq!(
        s["CardPropertyDefinition"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::PROPERTY_NAME_MAX_CHARS)
    );
    assert_eq!(
        s["BoardFormSettings"]["properties"]["fields"]["maxItems"],
        json!(fvoci_model::FORM_FIELDS_MAX)
    );
    assert_eq!(
        s["CanvasPositions"]["maxProperties"],
        json!(fvoci_model::CANVAS_POSITIONS_MAX)
    );
    assert_eq!(
        s["CanvasPoint"]["properties"]["x"]["maximum"].as_f64(),
        Some(fvoci_model::CANVAS_COORDINATE_MAX)
    );
    assert_eq!(
        s["RelationLinks"]["maxItems"],
        json!(fvoci_model::RELATION_LIMIT)
    );
    assert_eq!(
        s["RelationLink"]["properties"]["lagDays"]["maximum"],
        json!(fvoci_model::RELATION_LAG_MAX)
    );
}

#[test]
fn published_schema_and_query_bounds_match_feature_constants() {
    let doc = parsed_document();
    let s = &doc["components"]["schemas"];

    // B10, B15: query parameter bounds
    assert_eq!(
        query_param(&doc, "searchPublicSite", "q")["schema"]["maxLength"],
        json!(crate::app::SITE_SEARCH_MAX_CHARS)
    );
    assert_eq!(
        query_param(&doc, "listReaderItems", "q")["schema"]["maxLength"],
        json!(fvoci_model::reader::SEARCH_MAX_CHARS)
    );
    assert_eq!(
        query_param(&doc, "listGoals", "q")["schema"]["maxLength"],
        json!(fvoci_model::goal::GOAL_SEARCH_MAX_CHARS)
    );
    assert_eq!(
        query_param(&doc, "getWorkspaceGraph", "limit")["schema"]["maximum"],
        json!(fvoci_model::GRAPH_MAX_LIMIT)
    );

    // B13, B14, B16, B18, B20
    assert_eq!(
        s["CreateTimeEntryRequest"]["properties"]["note"]["maxLength"],
        json!(fvoci_model::TIME_ENTRY_NOTE_MAX_CHARS)
    );
    assert_eq!(
        s["NewJournalEntry"]["properties"]["tags"]["maxItems"],
        json!(fvoci_model::journal::JOURNAL_ENTRY_MAX_TAGS)
    );
    assert_eq!(
        s["NewDiaryEntry"]["properties"]["weather"]["maxLength"],
        json!(fvoci_model::ENTRY_NOTE_MAX_CHARS)
    );
    assert_eq!(
        s["FsrsCard"]["properties"]["front"]["maxLength"],
        json!(fvoci_model::fsrs::FSRS_CARD_TEXT_MAX_CHARS)
    );
    assert_eq!(
        s["FsrsSourceAnchor"]["properties"]["sectionAnchor"]["maxLength"],
        json!(fvoci_model::fsrs::FSRS_SECTION_ANCHOR_MAX_CHARS)
    );
    assert_eq!(
        s["NewTripExpense"]["properties"]["amountMinor"]["maximum"],
        json!(fvoci_model::TRIP_MAX_AMOUNT_MINOR)
    );
    assert_eq!(
        s["NewTripExpense"]["properties"]["currency"]["maxLength"],
        json!(fvoci_model::TRIP_MAX_CURRENCY_CHARS)
    );
    assert_eq!(
        s["OrgEmbeddingsChange"]["properties"]["model"]["maxLength"],
        json!(fvoci_model::search::embedding::MAX_MODEL_CHARS)
    );
    assert_eq!(
        s["OrgEmbeddingsChange"]["properties"]["endpoint"]["maxLength"],
        json!(fvoci_model::search::embedding::MAX_ENDPOINT_CHARS)
    );
}

#[test]
fn published_schema_bounds_match_remaining_feature_constants() {
    let doc = parsed_document();
    let s = &doc["components"]["schemas"];

    // B21–B26
    assert_eq!(
        s["CreateGoal"]["properties"]["description"]["maxLength"],
        json!(fvoci_model::goal::GOAL_DESCRIPTION_MAX_CHARS)
    );
    assert_eq!(
        s["CreateRoutine"]["properties"]["title"]["maxLength"],
        json!(fvoci_model::routine::ROUTINE_TITLE_MAX_CHARS)
    );
    assert_eq!(
        s["NewBoardCardTemplate"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::board_template::CARD_TEMPLATE_NAME_MAX_CHARS)
    );
    assert_eq!(
        s["NewInlineCommentThread"]["properties"]["body"]["maxLength"],
        json!(fvoci_model::inline_comment::INLINE_COMMENT_BODY_MAX_CHARS)
    );
    assert_eq!(
        s["FeedbackSubmissionRequest"]["properties"]["message"]["maxLength"],
        json!(fvoci_model::feedback::FEEDBACK_MESSAGE_MAX_CHARS)
    );
    assert_eq!(
        s["CreateReaderHighlight"]["properties"]["note"]["maxLength"],
        json!(fvoci_model::reader::NOTE_MAX_CHARS)
    );
    assert_eq!(
        s["CreateCitationRequest"]["properties"]["quote"]["maxLength"],
        json!(fvoci_model::paper::CITATION_QUOTE_MAX_CHARS)
    );
    assert_eq!(
        s["NewApiToken"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::API_TOKEN_NAME_MAX_CHARS)
    );
    assert_eq!(
        s["NewDavToken"]["properties"]["name"]["maxLength"],
        json!(fvoci_model::dav::DAV_TOKEN_NAME_MAX_CHARS)
    );
    assert_eq!(
        s["CreateRevisionSealRequest"]["properties"]["note"]["maxLength"],
        json!(fvoci_model::wiki_seal::SEAL_NOTE_MAX_CHARS)
    );
    assert_eq!(
        s["JoinWaitlistRequest"]["properties"]["note"]["maxLength"],
        json!(fvoci_model::signup_valve::WAITLIST_NOTE_MAX_CHARS)
    );
}

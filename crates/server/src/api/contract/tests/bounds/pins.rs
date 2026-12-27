use serde_json::json;

use super::Pins;

pub(super) fn pin_all(p: &mut Pins) {
    pin_auth_ai_automations(p);
    pin_boards_and_containers(p);
    pin_bookings(p);
    pin_catalog_and_goals(p);
    pin_routines_time_and_courses(p);
    pin_fsrs_and_trips(p);
    pin_org_and_reader(p);
    pin_papers_and_ops(p);
}

fn pin_auth_ai_automations(p: &mut Pins) {
    use fvoci_model::{
        AI_MAX_API_KEY_CHARS as AI_KEY, AI_MAX_LANGUAGE_CHARS as AI_LANG,
        AI_MAX_MODEL_CHARS as AI_MODEL, AI_MAX_PROMPT_CHARS as AI_PROMPT,
        AUTOMATION_ACTIONS_MAX as AUTO_ACT, AUTOMATION_CONDITIONS_MAX as AUTO_COND,
        AUTOMATION_DAYS_MAX as AUTO_DAYS, AUTOMATION_NAME_MAX_CHARS as AUTO_NAME,
        AUTOMATION_NOTIFY_MAX as AUTO_NOTIFY, AUTOMATION_TEXT_MAX_CHARS as AUTO_TXT,
        DISPLAY_NAME_MAX_LENGTH as DISP_MAX, Language, MAX_CREDENTIALS as MAX_CRED,
        MINIMUM_PASSWORD_LENGTH as PW_MIN, NAME_PART_MAX_LENGTH as PART_MAX,
        ORGANIZATION_NAME_MAX_LENGTH as ORG_MAX, POLICY_VERSION_MAX_CHARS as POLICY_MAX,
        USERNAME_MAX_LENGTH as USER_MAX, ai, passkey::PASSKEY_LABEL_MAX_CHARS as PK_LABEL,
    };
    let (af_inst, af_cards) = (
        ai::AI_AUTOFILL_CUSTOM_INSTRUCTION_MAX_CHARS,
        ai::AI_AUTOFILL_MAX_CARDS,
    );
    let (ask_q, ask_scope) = (
        ai::AI_WORKSPACE_QUESTION_MAX_CHARS,
        ai::AI_WORKSPACE_SCOPE_CONTAINERS_MAX,
    );
    let (ai_url, ai_conv) = (ai::AI_MAX_BASE_URL_CHARS, ai::AI_MAX_CONVERSATION_ID_CHARS);
    let uuid = fvoci_model::new_id().len();
    let autos = "Automation/allOf/0 AutomationPatch AutomationSettings NewAutomation";
    let ai_lang = "AiAssistRequest BoardAiAutofillRequest WorkspaceAiAskRequest";
    let parts = "firstName lastName latinFirstName latinLastName";
    p.max_lens(&[
        ("AccountChange", parts, PART_MAX),
        ("AccountChange", "customName", DISP_MAX),
        ("RegisterRequest NewAccount", "username", USER_MAX),
        ("RegisterRequest NewAccount", "displayName", DISP_MAX),
        (
            "RegisterRequest NewAccount",
            "acceptedTermsVersion acceptedPrivacyVersion",
            POLICY_MAX,
        ),
        ("RegisterRequest", "organizationName", ORG_MAX),
        ("OrganizationPatch", "name", ORG_MAX),
        ("SettingsChange", "language", Language::MAX_LENGTH),
        ("AiAssistRequest", "blockId containerId", uuid),
        ("AiAssistRequest", "prompt", AI_PROMPT),
        ("AiAssistRequest", "excerpt", ai::AI_MAX_CONTEXT_CHARS),
        (
            "AiAssistRequest WorkspaceAiAskRequest",
            "conversationId",
            ai_conv,
        ),
        (ai_lang, "language", AI_LANG),
        ("BoardAiAutofillRequest", "customInstruction", af_inst),
        ("OrgAiSettingsChange OrgAiTestRequest", "apiKey", AI_KEY),
        ("OrgAiSettingsChange OrgAiTestRequest", "baseUrl", ai_url),
        ("OrgAiSettingsChange OrgAiTestRequest", "model", AI_MODEL),
        ("AutomationCondition/oneOf/0", "value", AUTO_TXT),
        ("AutomationTrigger/oneOf/1", "to", AUTO_TXT),
        ("AutomationValue/oneOf/0", "text", AUTO_TXT),
    ]);
    p.str1s(&[
        ("AccountChange", "username", USER_MAX),
        ("NewOrganization WorkspaceName TeamName", "name", ORG_MAX),
        ("NewPasskey PasskeyRename", "label", PK_LABEL),
        ("BoardAiAutofillRequest", "propertyId", 128),
        ("WorkspaceAiAskRequest", "question", ask_q),
        (autos, "name", AUTO_NAME),
        ("AutomationAction/oneOf/4", "text", AUTO_TXT),
    ]);
    p.max_items(&[
        ("AccountChange", "credentials", MAX_CRED),
        ("WorkspaceAiAskRequest", "scopeContainerIds", ask_scope),
        (autos, "conditions", AUTO_COND),
        ("AutomationAction/oneOf/5", "userIds", AUTO_NOTIFY),
    ]);
    p.items1(&[
        ("BoardAiAutofillRequest", "cardIds", af_cards),
        (autos, "actions", AUTO_ACT),
    ]);
    let pw = "RegisterRequest NewAccount SetPasswordRequest FinishPasswordReset";
    p.prop(pw, "password", "minLength", &json!(PW_MIN));
    p.prop(
        "ChangePasswordRequest",
        "newPassword",
        "minLength",
        &json!(PW_MIN),
    );
    p.range("AutomationValue/oneOf/3", "days", -AUTO_DAYS, AUTO_DAYS);
}

fn pin_boards_and_containers(p: &mut Pins) {
    use fvoci_model::board_template::{
        CARD_TEMPLATE_ICON_MAX_CHARS as T_ICON, CARD_TEMPLATE_NAME_MAX_CHARS as T_NAME,
        CARD_TEMPLATE_TITLE_PATTERN_MAX_CHARS as T_PAT,
    };
    use fvoci_model::card_key::{
        CARD_ID_PREFIX_MAX_LEN as PFX_MAX, CARD_ID_PREFIX_MIN_LEN as PFX_MIN,
    };
    use fvoci_model::{
        ASSIGNMENT_OPTIONS_MAX as ASSIGN_OPT, BLOCK_TITLE_MAX_CHARS as BLK_TITLE,
        CANVAS_COORDINATE_MAX as C_COORD, CANVAS_POSITIONS_MAX as C_POS,
        CARD_ORDER_STORED_MAX_CHARS as ORD_MAX, CATEGORY_NAME_MAX_CHARS as CAT_NAME,
        CONTAINER_DESCRIPTION_MAX_CHARS as C_DESC, CONTAINER_TITLE_MAX_CHARS as C_TITLE,
        FIELD_CONDITIONS_MAX as F_RULES, FORM_FIELDS_MAX as F_FIELDS,
        FORM_HELP_MAX_CHARS as F_HELP, FORM_LABEL_MAX_CHARS as F_LABEL,
        FORM_NOTE_MAX_CHARS as F_NOTE, FORM_TEXT_MAX_CHARS as F_TEXT,
        INITIAL_MEMBERS_MAX as INIT_MEM, MOST_PERIODS, PROPERTY_NAME_MAX_CHARS as PROP_NAME,
        RELATION_LAG_MAX as LAG_MAX, RELATION_LAG_MIN as LAG_MIN, RELATION_LIMIT,
        appearance::MAX_COVER_POSITION as COVER_MAX,
    };

    let titled = "Block Card CardPatch FormSubmission NewCard NewPage NewUnit PageDuplicate \
                  PagePatch UnitPatch";
    let ctrs = "Container ContainerPatch NewCourse NewDiary NewJournal NewTrip";
    let forms = "BoardForm/allOf/0 BoardFormPatch BoardFormSettings NewBoardForm";
    let tmpls = "BoardCardTemplate BoardCardTemplatePatch NewBoardCardTemplate";
    p.max_lens(&[
        (titled, "title", BLK_TITLE),
        (ctrs, "title", C_TITLE),
        ("CopyContainerToWorkspaceRequest", "title", C_TITLE),
        (ctrs, "description", C_DESC),
        ("Container ContainerPatch", "cardIdPrefix", PFX_MAX),
        ("Card", "order", ORD_MAX),
        ("Category CategoryPatch NewCategory", "name", CAT_NAME),
        ("CardPropertyDefinition", "name", PROP_NAME),
        (forms, "consentText description thankYouMessage", F_TEXT),
        (forms, "submitLabel title titleFieldLabel", F_LABEL),
        ("FormField", "helpText", F_HELP),
        ("FormField", "label", F_LABEL),
        ("FormSubmission", "note", F_NOTE),
        (tmpls, "icon", T_ICON),
        (tmpls, "titlePattern", T_PAT),
    ]);
    p.str1s(&[(tmpls, "name", T_NAME)]);
    p.max_items(&[
        (forms, "fields", F_FIELDS),
        ("FormField", "conditions", F_RULES),
        ("InitialContainerMembers", "teams users", INIT_MEM),
        ("RandomAssignment", "optionIds", ASSIGN_OPT),
    ]);
    p.prop("Container", "cardIdPrefix", "minLength", &json!(PFX_MIN));
    p.prop(
        "Container",
        "cardIdPrefix",
        "pattern",
        &json!("^[A-Z][A-Z0-9]{1,7}$"),
    );
    p.prop("NewCategory", "name", "minLength", &json!(1));
    p.prop(forms, "title", "minLength", &json!(1));
    p.prop("FormSubmission", "title", "minLength", &json!(1));
    p.exact(
        "/components/schemas/CanvasPositions/maxProperties",
        json!(C_POS),
    );
    p.range("CanvasPoint", "x y", -C_COORD, C_COORD);
    p.exact(
        "/components/schemas/RelationLinks/maxItems",
        json!(RELATION_LIMIT),
    );
    p.range("RelationLink", "lagDays", LAG_MIN, LAG_MAX);
    p.range("TemplateRecurrence", "day", 1, 31);
    p.range(
        "PageAppearance PutAppearanceRequest",
        "coverPosition",
        0,
        COVER_MAX,
    );
    p.range("Recurrence", "every", 1, MOST_PERIODS);
    p.exact("/components/schemas/UserIds/minItems", json!(1));
    p.exact(
        "/components/schemas/UserIds/maxItems",
        json!(crate::api::MAX_USER_IDS),
    );
    p.exact(
        "/components/schemas/ReferenceIds/maxItems",
        json!(crate::app::MAX_REFERENCE_IDS),
    );
    let numbered = "Block Card CompactCard Favorite LinkedBlock SearchHit";
    p.prop(numbered, "number", "minimum", &json!(1));
    p.prop("Card", "recurredToNumber", "minimum", &json!(1));
    p.prop("SearchHit", "page", "minimum", &json!(1));
    p.prop("SearchTripDay TodayTripNote", "place", "minimum", &json!(1));
    p.prop("TripExpenseSplitInput", "weight", "minimum", &json!(1));
}

fn pin_bookings(p: &mut Pins) {
    use fvoci_model::scheduling::booking::{BOOKING_BUFFER_MINUTES_MAX, BOOKING_PER_DAY_MAX};

    let buffers = "bufferBeforeMinutes bufferAfterMinutes";
    p.range("BookingWindow", buffers, 0, BOOKING_BUFFER_MINUTES_MAX);
    p.range("BookingWindow", "maxBookingsPerDay", 1, BOOKING_PER_DAY_MAX);
}

fn pin_catalog_and_goals(p: &mut Pins) {
    use fvoci_model::catalog::{
        CATALOG_DESCRIPTION_MAX_CHARS as C_DESC, CATALOG_ICON_MAX_CHARS as C_ICON,
        CATALOG_TITLE_MAX_CHARS as C_TITLE, ENTRY_ADDRESS_MAX_CHARS as E_ADDR,
        ENTRY_MAPS_URL_MAX_CHARS as E_URL, ENTRY_MAX_TAGS as E_TAGS,
        ENTRY_NOTES_MAX_CHARS as E_NOTES, ENTRY_ONE_LINER_MAX_CHARS as E_ONE,
        ENTRY_PLACE_NAME_MAX_CHARS as E_PLACE, ENTRY_REGION_MAX_CHARS as E_REG,
        ENTRY_SUBTITLE_MAX_CHARS as E_SUB, ENTRY_TAG_MAX_CHARS as E_TAG,
        ENTRY_TITLE_MAX_CHARS as E_TITLE,
    };
    use fvoci_model::goal::{
        CHECKIN_NOTE_MAX_CHARS as CI_NOTE, GOAL_DESCRIPTION_MAX_CHARS as G_DESC,
        GOAL_PERIOD_MAX_CHARS as G_PER, GOAL_SORT_ORDER_MAX as G_SORT,
        GOAL_TITLE_MAX_CHARS as G_TITLE, KEY_RESULT_UNIT_MAX_CHARS as KR_UNIT,
        KEY_RESULT_VALUE_LIMIT as KR_VAL, KEY_RESULT_WEIGHT_MAX as KR_WT,
    };

    let c = "CreateCatalog PatchCatalog";
    let e = "CreateCatalogEntry PatchCatalogEntry";
    let g = "CreateGoal PatchGoal";
    let kr = "CreateKeyResult PatchKeyResult";
    let ci_notes = "blockersNote nextFocusNote progressNote";
    p.max_lens(&[
        (c, "description", C_DESC),
        (c, "icon", C_ICON),
        (e, "countryCode", 2),
        (e, "formattedAddress", E_ADDR),
        (e, "locationText mapsUrl", E_URL),
        (e, "notes", E_NOTES),
        (e, "oneLiner", E_ONE),
        (e, "placeName", E_PLACE),
        (e, "region", E_REG),
        (e, "subtitle", E_SUB),
        ("ParseCatalogLocation", "text", E_URL),
        (g, "description", G_DESC),
        (g, "periodLabel", G_PER),
        ("CreateGoalCheckin", ci_notes, CI_NOTE),
        (kr, "unit", KR_UNIT),
    ]);
    p.str1s(&[
        (c, "title", C_TITLE),
        (e, "title", E_TITLE),
        (g, "title", G_TITLE),
        (kr, "title", G_TITLE),
    ]);
    p.max_items(&[(e, "tags", E_TAGS)]);
    p.item_max(e, "tags", E_TAG);
    p.range(e, "lat", -90, 90);
    p.range(e, "lng", -180, 180);
    p.range(e, "ratingHalf", 1, 10);
    p.range("PatchGoal PatchKeyResult", "sortOrder", 0, G_SORT);
    p.range("CreateGoalCheckin", "progressPercent", 0, 100);
    p.range(kr, "currentValue startValue targetValue", -KR_VAL, KR_VAL);
    p.pos_max(kr, "weight", KR_WT);
}

fn pin_routines_time_and_courses(p: &mut Pins) {
    use fvoci_model::journal::{
        JOURNAL_ENTRY_MAX_TAGS as J_TAGS, JOURNAL_ENTRY_TAG_MAX_CHARS as J_TAG,
        JOURNAL_ENTRY_TITLE_MAX_CHARS as J_TITLE,
    };
    use fvoci_model::routine::{
        ROUTINE_ICON_MAX_CHARS as R_ICON, ROUTINE_NOTE_MAX_CHARS as R_NOTE,
        ROUTINE_TITLE_MAX_CHARS as R_TITLE, ROUTINE_UNIT_MAX_CHARS as R_UNIT,
        ROUTINE_VALUE_MAX as R_VAL,
    };
    use fvoci_model::{
        ENTRY_NOTE_MAX_CHARS as DIARY_NOTE, MAX_REVIEW_INTERVAL_DAYS as REV_MAX, MAX_TIME_MILLIS,
        MIN_REVIEW_INTERVAL_DAYS as REV_MIN, STUDY_DAYS_ALL, TIME_ENTRY_NOTE_MAX_CHARS as TE_NOTE,
        UNIT_AMOUNT_MAX, UNIT_AMOUNT_MIN,
    };

    let r = "CreateRoutine PatchRoutine";
    let je = "NewJournalEntry JournalEntryPatch";
    let te = "CreateTimeEntryRequest StartTimeEntryRequest TimeEntry TimeEntryPatch";
    let diary = "DiaryEntry DiaryEntryPatch NewDiaryEntry";
    p.max_lens(&[
        (r, "icon", R_ICON),
        (r, "unit", R_UNIT),
        ("PutRoutineLog", "note", R_NOTE),
        (te, "note", TE_NOTE),
        (je, "title", J_TITLE),
        (diary, "place weather", DIARY_NOTE),
    ]);
    p.str1s(&[(r, "title", R_TITLE)]);
    p.max_items(&[(je, "tags", J_TAGS)]);
    p.item_max(je, "tags", J_TAG);
    p.range(r, "targetDaysPerWeek", 1, 7);
    p.pos_max(r, "targetValue", R_VAL);
    p.range("PutRoutineLog", "value", 0.0, R_VAL);
    p.range(
        "CreateTimeEntryRequest TimeEntryPatch",
        "startedAt endedAt",
        0,
        MAX_TIME_MILLIS,
    );
    let sched = "CourseSchedule CourseScheduleUpdate RedistributeScheduleRequest";
    p.range(sched, "studyDays", 1, STUDY_DAYS_ALL);
    let units = "Unit UnitNode NewUnit UnitPatch ScheduledUnit LearningTodayItem";
    p.range(units, "amount", UNIT_AMOUNT_MIN, UNIT_AMOUNT_MAX);
    p.range(
        "CompleteUnitReview",
        "scheduleNextIntervalDays",
        REV_MIN,
        REV_MAX,
    );
    p.range("ScheduleUnitReview", "intervalDays", REV_MIN, REV_MAX);
}

fn pin_fsrs_and_trips(p: &mut Pins) {
    use fvoci_model::fsrs::{
        FSRS_CARD_TEXT_MAX_CHARS as F_TXT, FSRS_MAX_TAGS as F_TAGS,
        FSRS_SECTION_ANCHOR_MAX_CHARS as F_SEC, FSRS_SOURCE_MAX_PAGE as F_PAGE,
        FSRS_SOURCE_QUOTE_MAX_CHARS as F_QUOTE, FSRS_SOURCE_TARGET_MAX_CHARS as F_TGT,
        FSRS_TAG_MAX_CHARS as F_TAG, MAX_CLOZE_INDEX, MIN_CLOZE_INDEX,
    };
    use fvoci_model::{
        GEO_MAX_LANGUAGE_CHARS as GEO_LANG, GEO_MAX_QUERY_CHARS as GEO_Q,
        GEO_MAX_REGION_CHARS as GEO_REG, TRIP_MAX_AMOUNT_MINOR as T_AMT,
        TRIP_MAX_CURRENCY_CHARS as T_CUR, TRIP_MAX_FILE_IDS as T_FILES,
        TRIP_MAX_NOTE_CHARS as T_NOTE, TRIP_MAX_SHORT_CHARS as T_SHORT,
        TRIP_MAX_SORT_ORDER as T_SORT, TRIP_MAX_SPLITS_PER_EXPENSE as T_SPLITS,
        TRIP_MAX_TITLE_CHARS as T_TITLE,
    };

    let fsrs_cards = "CreateFsrsCard FsrsCard PatchFsrsCard";
    let ex = "NewTripExpense TripExpensePatch";
    let tr = "NewTripTraveler TripTravelerPatch";
    p.max_lens(&[
        (fsrs_cards, "front back", F_TXT),
        ("CreateHighlightCard", "front back", F_TXT),
        ("FsrsSourceAnchor", "quote", F_QUOTE),
        ("FsrsSourceAnchor", "sectionAnchor", F_SEC),
        ("FsrsSourceAnchor", "targetId", F_TGT),
        (ex, "notes", T_NOTE),
        (tr, "role", T_SHORT),
        ("TripLocationParseRequest", "text", GEO_Q),
        ("TripPlacesSearchRequest", "query", GEO_Q),
        ("TripPlacesSearchRequest", "languageCode", GEO_LANG),
        ("TripPlacesSearchRequest", "regionCode", GEO_REG),
    ]);
    p.str1s(&[
        (ex, "currency", T_CUR),
        (ex, "title", T_TITLE),
        (
            "TripSettingsUpdate",
            "defaultTripCurrency homeCurrency",
            T_CUR,
        ),
        (tr, "name", T_TITLE),
    ]);
    p.max_items(&[
        (fsrs_cards, "tags", F_TAGS),
        (ex, "fileIds", T_FILES),
        (ex, "splits", T_SPLITS),
    ]);
    p.item_max(fsrs_cards, "tags", F_TAG);
    p.prop(ex, "currency", "pattern", &json!("^[A-Za-z]{1,8}$"));
    let cur = "defaultTripCurrency homeCurrency";
    p.prop(
        "TripSettingsUpdate",
        cur,
        "pattern",
        &json!("^[A-Za-z]{1,8}$"),
    );
    p.range(fsrs_cards, "clozeIndex", MIN_CLOZE_INDEX, MAX_CLOZE_INDEX);
    p.range("FsrsSourceAnchor", "pageNumber", 1, F_PAGE);
    p.range(ex, "amountMinor", 0, T_AMT);
    p.range("TripExpenseSplitInput", "shareMinor", 0, T_AMT);
    p.range("TripSettingsUpdate", "budgetHomeMinor", 0, T_AMT);
    p.range(tr, "sortOrder", -T_SORT, T_SORT);
}

fn pin_org_and_reader(p: &mut Pins) {
    use fvoci_model::inline_comment::{
        INLINE_COMMENT_ANCHOR_MAX_CHARS as IC_ANCHOR, INLINE_COMMENT_BODY_MAX_CHARS as IC_BODY,
        INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX as IC_MENT,
    };
    use fvoci_model::reader::{
        FEED_TITLE_MAX_CHARS as RD_TITLE, FOLDER_MAX_CHARS as RD_FOLD, MAX_TAGS as RD_TAGS,
        NOTE_MAX_CHARS as RD_NOTE, OFFSET_MAX_UTF16 as RD_OFF, QUOTE_MAX_CHARS as RD_QUOTE,
        TAG_MAX_CHARS as RD_TAG, URL_MAX_CHARS as RD_URL,
    };
    use fvoci_model::search::embedding::{
        MAX_ENDPOINT_CHARS as EMB_EP, MAX_KEY_CHARS as EMB_KEY, MAX_MODEL_CHARS as EMB_MOD,
    };
    use fvoci_model::{
        GEO_MAX_API_KEY_CHARS as GEO_KEY, ORG_DOMAIN_MAX_BYTES as DOM_MAX,
        WEBHOOK_DESCRIPTION_MAX_CHARS as WH_DESC, WEBHOOK_URL_MAX_CHARS as WH_URL,
    };

    let cm = "NewInlineCommentThread NewInlineCommentMessage InlineCommentMessagePatch";
    let wh = "NewWebhookEndpoint WebhookEndpointPatch";
    p.max_lens(&[
        ("OrgEmbeddingsChange", "apiKey", EMB_KEY),
        ("OrgEmbeddingsChange", "endpoint", EMB_EP),
        ("OrgEmbeddingsChange", "model", EMB_MOD),
        ("OrgGeoSettingsChange", "apiKey", GEO_KEY),
        ("NewOrgVerifiedDomain", "domain", DOM_MAX),
        (wh, "description", WH_DESC),
        (wh, "url", WH_URL),
        ("NewInlineCommentThread", "anchorQuote", IC_ANCHOR),
        ("CreateReaderFeed PatchReaderFeed", "folder", RD_FOLD),
        (
            "CreateReaderHighlight PatchReaderHighlight",
            "note",
            RD_NOTE,
        ),
    ]);
    p.str1s(&[
        (cm, "body", IC_BODY),
        ("ClipReaderUrl CreateReaderFeed", "url", RD_URL),
        ("PatchReaderFeed", "title", RD_TITLE),
        ("CreateReaderHighlight", "quoteText", RD_QUOTE),
    ]);
    p.max_items(&[
        (cm, "mentions", IC_MENT),
        ("ClipReaderUrl PatchReaderItem", "tags", RD_TAGS),
    ]);
    p.item_max("ClipReaderUrl PatchReaderItem", "tags", RD_TAG);
    p.range("CreateReaderHighlight", "startOffset endOffset", 0, RD_OFF);
}

fn pin_papers_and_ops(p: &mut Pins) {
    use fvoci_model::paper::{
        CITATION_QUOTE_MAX_CHARS as P_QUOTE, PAPER_MAX_PAGE_NUMBER as P_PAGE,
        VISIBILITY_BATCH_MAX_ITEMS as P_BATCH,
    };
    use fvoci_model::{
        API_TOKEN_MAX_DAYS as PAT_DAYS, API_TOKEN_MAX_WORKSPACES as PAT_WS,
        API_TOKEN_NAME_MAX_CHARS as PAT_NAME, OPERATOR_REASON_MAX_CHARS as OP_REASON, ai, dav,
        feedback as fb, knowledge, signup_valve as sv, wiki_seal as ws,
    };

    let op_ref = ai::OPENCODE_APPROVAL_REFERENCE_MAX_CHARS;
    p.max_lens(&[
        ("CreateCitationRequest", "quote", P_QUOTE),
        (
            "CreateRevisionSealRequest CounterSignSealRequest",
            "note",
            ws::SEAL_NOTE_MAX_CHARS,
        ),
        (
            "JoinWaitlistRequest",
            "language",
            sv::WAITLIST_LANGUAGE_MAX_CHARS,
        ),
        ("JoinWaitlistRequest", "note", sv::WAITLIST_NOTE_MAX_CHARS),
    ]);
    p.str1s(&[
        (
            "FeedbackSubmissionRequest",
            "summary",
            fb::FEEDBACK_SUMMARY_MAX_CHARS,
        ),
        (
            "FeedbackSubmissionRequest",
            "message",
            fb::FEEDBACK_MESSAGE_MAX_CHARS,
        ),
        ("NewApiToken", "name", PAT_NAME),
        ("NewDavToken", "name", dav::DAV_TOKEN_NAME_MAX_CHARS),
        (
            "UpdateSignupValveRequest OperatorOpencodeApprovalRequest",
            "reason",
            OP_REASON,
        ),
        ("OperatorOpencodeApprovalRequest", "reference", op_ref),
        ("RelayEvent", "id", 200),
    ]);
    p.max_items(&[("NewApiToken", "workspaceIds", PAT_WS)]);
    p.items1(&[
        ("BatchVisibilityRequest", "items", P_BATCH),
        ("RelayEvent", "recipients", 100),
    ]);
    p.range("CreateCitationRequest", "page", 1, P_PAGE);
    p.range("NewApiToken", "expiresInDays", 1, PAT_DAYS);
    p.range("NewDavToken", "expiresInDays", 1, dav::DAV_TOKEN_MAX_DAYS);
    p.range("NoteQuery", "limit", 1, knowledge::NOTE_QUERY_LIMIT_MAX);
    p.exact(
        "/components/schemas/AnnotationColor/pattern",
        json!("^#[0-9a-fA-F]{6}$"),
    );
    p.exact("/components/schemas/LibraryTag/minLength", json!(1));
    p.exact(
        "/components/schemas/LibraryTag/maxLength",
        json!(dav::library_sync::LIBRARY_TAG_MAX_CHARS),
    );
    p.exact(
        "/components/schemas/ZoteroItemKey/pattern",
        json!("^[A-Z0-9]{8}$"),
    );
    p.exact(
        "/components/schemas/ZoteroLibraryId/pattern",
        json!("^(users|groups)/[1-9][0-9]{0,18}$"),
    );
}

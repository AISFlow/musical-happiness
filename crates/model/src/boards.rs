//! The wire types of boards, by name: their cards and the cards' properties, their
//! views, their forms and their automations. The crate's root re-exports them all.

pub use crate::automation::{
    AUTOMATION_ACTIONS_MAX, AUTOMATION_ACTIONS_PER_CARD, AUTOMATION_CONDITIONS_MAX,
    AUTOMATION_DAYS_MAX, AUTOMATION_NAME_MAX_CHARS, AUTOMATION_NOTIFY_MAX, AUTOMATION_RUNS_KEPT,
    AUTOMATION_TEXT_MAX_CHARS, AUTOMATIONS_PER_BOARD, Automation, AutomationAction,
    AutomationCondition, AutomationDryRun, AutomationDryRunRequest, AutomationEffect,
    AutomationEvent, AutomationPatch, AutomationPause, AutomationPlan, AutomationRun,
    AutomationRunOutcome, AutomationRunReason, AutomationSettings, AutomationTrigger,
    AutomationValue, CreatedFrom, DryRunRule, DryRunVerdict, ParseAutomationWordError, PlanRefusal,
    plan as plan_automation,
};
pub use crate::board_form::{
    ASKED_TYPES, ASSIGNMENT_OPTIONS_MAX, AssignmentStrategy, BoardForm, BoardFormPatch,
    BoardFormSettings, CONSENT_DIGEST_CHARS, ConditionMode, ConditionOperator, ConsentChanged,
    ConsentGiven, FIELD_CONDITIONS_MAX, FORM_ANSWER_MAX_CHARS, FORM_FIELDS_MAX,
    FORM_HELP_MAX_CHARS, FORM_LABEL_MAX_CHARS, FORM_NOTE_MAX_CHARS, FORM_TEXT_MAX_CHARS,
    FORMS_PER_BOARD, FieldCondition, FormConsentRecord, FormField, FormSubmission, FormSubmitted,
    PublicBoardForm, PublicFormField, RandomAssignment, consent_digest, submitted_values,
};
pub use crate::board_ops::{
    BlankBoardScaffolding, BoardLocale, BoardViewPatch, CardBatchIds, CardBatchPatch, CardDuePoint,
    CardMovesRequest, CardMovesResult, CategoryContainerUpdate, CategoryPatch,
    ContainerPermissions, CopiedContainerResult, CopyContainerToWorkspaceRequest, DoneWhen,
    DuplicateAs, MAX_CARD_BATCH, NewCardAttachment, RestoredCards, default_blank_board_scaffolding,
    extract_card_due_first_date, extract_card_due_point, is_card_done,
};
pub use crate::card::{
    CARD_ICON_FIELD, CARD_PREVIEW_TEXT_LENGTH, CARDS_PER_BOARD, Card, CardError, CardPatch,
    CardPreview, CardPreviewEntry, CompactCard, MAX_CARD_DEPTH,
};
pub use crate::card_event::{
    CardChange, CardEvent, CardEventAutomation, CardEventKind, ParseCardEventKindError,
    card_changes,
};
pub use crate::card_order::{
    CARD_ORDER_MAX_CHARS, CARD_ORDER_STORED_MAX_CHARS, CardPlacing, PlacedCard, card_order_of,
    is_card_order, place_cards_at, sort_placed,
};
pub use crate::card_property::{
    CardPropertyDefinition, CardPropertyError, DATE_PROPERTY_TYPE, PROPERTY_NAME_MAX_CHARS,
    ParsePropertyColorError, ParsePropertyTypeError, PersonProperties, PropertyColor,
    PropertyOption, PropertyType, assigned_users, clear_values_of_another_kind,
    validate_block_properties, validate_card_property_definitions, validate_card_property_kinds,
    validate_card_property_shapes, validate_card_property_values,
};
pub use crate::card_revert::{CardRevertBatch, CardRevertItem, RevertedCards, TakeBackNext};
pub use crate::view_canvas::{
    CANVAS_COORDINATE_MAX, CANVAS_POSITIONS_FIELD, CANVAS_POSITIONS_MAX, CanvasPoint,
};
pub use crate::view_fields::{
    BoardViewDuplicate, BoardViewMove, BoardViewWrite, FILTER_DATE_TODAY, FILTER_PERSON_ME,
    GanttZoom, NewBoardView, ParseViewTypeError, SHARED_VIEW_MEMBERS, VIEW_ORDER_MAX_CHARS,
    ViewFieldsError, ViewType, drop_malformed_view_fields, gantt_dependency_property_ids,
    place_view_at, sort_board_views, spread_view_orders, validate_view_fields,
    validate_view_filter_values, view_order_of,
};

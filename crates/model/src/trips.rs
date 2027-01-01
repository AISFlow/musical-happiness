//! The wire types of trips, by name: their notes, travelers and expenses, the places
//! and the routes of a day, and the settlement. The crate's root re-exports them all.

pub use crate::trip::{
    NewTripExpense, NewTripNote, NewTripTraveler, ParseTripEnumError, SharedTripSnapshot,
    TRIP_DAY_DATE_FIELD, TRIP_MAX_AMOUNT_MINOR, TRIP_MAX_CURRENCY_CHARS, TRIP_MAX_FILE_IDS,
    TRIP_MAX_NOTE_CHARS, TRIP_MAX_SEEDED_DAYS, TRIP_MAX_SHORT_CHARS, TRIP_MAX_SORT_ORDER,
    TRIP_MAX_SPLITS_PER_EXPENSE, TRIP_MAX_TITLE_CHARS, TRIP_SECTION_FIELD, TripExpense,
    TripExpenseCategory, TripExpensePatch, TripExpenseSplit, TripExpenseSplitInput,
    TripExpenseSplitMode, TripImportCounts, TripImportResult, TripList, TripNote, TripNotePatch,
    TripNoteSeed, TripSectionKind, TripSeedLanguage, TripSettings, TripSettingsUpdate,
    TripSnapshot, TripTransitMode, TripTraveler, TripTravelerPatch, check_note_fields, is_web_url,
    note_field_map, note_fields, seed_trip_notes, validate_expense_splits,
};
pub use crate::trip_geo::{
    decode_polyline, estimate_route_haversine, format_hhmm, parse_hhmm, parse_location_text,
};
pub use crate::trip_places::{
    NotePlace, TRIP_MAX_PLACES_PER_NOTE, TRIP_NOTE_LINE_TYPES, TRIP_PLACE_LABEL_MAX_CHARS,
    TripDaySummary, TripLeg, TripNotePlace, TripPlan, extract_note_places,
    extract_trip_note_places,
};
pub use crate::trip_settlement::{
    TripCategoryTotal, TripCurrencyTotal, TripDayExpenseTotal, TripSettlementSummary,
    TripSettlementTransfer, TripTravelerBalance, compute_trip_settlement, convert_to_home_minor,
    currency_minor_exponent, is_traveler_active_on, split_equal_minor,
};

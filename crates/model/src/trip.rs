//! Wire types of a trip (`ContainerKind::Trip`): its settings, travelers and
//! multi-currency expenses, its notes (an overview, its days and its Plan B, each a page
//! written together), and the snapshot of all of it.

mod expense_inputs;
mod inputs;
mod notes;
mod records;
mod snapshot;
mod validation;

pub use expense_inputs::{
    NewTripExpense, TripExpensePatch, TripExpenseSplitInput, validate_expense_splits,
};
pub use inputs::{NewTripTraveler, TripSettingsUpdate, TripTravelerPatch};
pub use notes::{
    NewTripNote, TRIP_DAY_DATE_FIELD, TRIP_MAX_SEEDED_DAYS, TRIP_SECTION_FIELD, TripNote,
    TripNotePatch, TripNoteSeed, TripSeedLanguage, check_note_fields, note_field_map, note_fields,
    seed_trip_notes,
};
pub use records::{
    ParseTripEnumError, TripExpense, TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode,
    TripSectionKind, TripSettings, TripTransitMode, TripTraveler,
};
pub use snapshot::{SharedTripSnapshot, TripImportCounts, TripImportResult, TripSnapshot};
pub use validation::{
    TRIP_MAX_AMOUNT_MINOR, TRIP_MAX_CURRENCY_CHARS, TRIP_MAX_FILE_IDS, TRIP_MAX_NOTE_CHARS,
    TRIP_MAX_SHORT_CHARS, TRIP_MAX_SORT_ORDER, TRIP_MAX_SPLITS_PER_EXPENSE, TRIP_MAX_TITLE_CHARS,
    TripList, is_web_url,
};

//! Wire types for the 4-tab Trip container (`ContainerKind::Trip`): settings, travelers,
//! itinerary stops, Plan B wishlist, bookings, multi-currency expenses, tasks, packing
//! checklists, emergency contacts, and snapshots.

mod inputs;
mod records;
mod snapshot;
mod tab_inputs;
mod validation;

pub use inputs::{
    NewTripStop, NewTripTraveler, NewTripWishlistItem, TripDayShiftRequest, TripDayShiftResult,
    TripSettingsUpdate, TripStopDemoteRequest, TripStopPatch, TripTravelerPatch,
    TripWishlistItemPatch, TripWishlistPromoteRequest,
};
pub use records::{
    ParseTripEnumError, TripBooking, TripBookingKind, TripContact, TripExpense,
    TripExpenseCategory, TripExpenseSplit, TripExpenseSplitMode, TripPackingItem, TripPackingScope,
    TripSettings, TripStop, TripTask, TripTransitMode, TripTraveler, TripWishlistCategory,
    TripWishlistItem,
};
pub use snapshot::{SharedTripSnapshot, TripImportCounts, TripImportResult, TripSnapshot};
pub use tab_inputs::{
    NewTripBooking, NewTripContact, NewTripExpense, NewTripPackingItem, NewTripTask,
    TripBookingPatch, TripContactPatch, TripExpensePatch, TripExpenseSplitInput,
    TripPackingItemPatch, TripTaskPatch, validate_expense_splits,
};
pub use validation::{
    TRIP_MAX_CURRENCY_CHARS, TRIP_MAX_FILE_IDS, TRIP_MAX_NOTE_CHARS, TRIP_MAX_POLYLINE_CHARS,
    TRIP_MAX_PRINCIPLES, TRIP_MAX_SHORT_CHARS, TRIP_MAX_SPLITS_PER_EXPENSE, TRIP_MAX_TITLE_CHARS,
    TRIP_MAX_URL_CHARS,
};

//! Continuation of `WORKSPACE_ROUTES` (Trip routes, Page Appearances, and Bookmark Unfurl)
//! split out to keep `inventory.rs` well under the 1,000-line test file limit.

macro_rules! with_more_workspace_routes {
    ($($base:expr),+ $(,)?) => {
        &[
            $($base,)+
            ("GET", "/trips", "listTrips"),
            ("POST", "/trips", "createTrip"),
            ("POST", "/trips/import-xlsx", "importTripXlsx"),
            ("GET", "/trips/{tripId}", "getTrip"),
            ("PUT", "/trips/{tripId}/settings", "putTripSettings"),
            ("GET", "/trips/{tripId}/travelers", "listTripTravelers"),
            ("POST", "/trips/{tripId}/travelers", "createTripTraveler"),
            (
                "PATCH",
                "/trips/{tripId}/travelers/{travelerId}",
                "patchTripTraveler",
            ),
            (
                "DELETE",
                "/trips/{tripId}/travelers/{travelerId}",
                "deleteTripTraveler",
            ),
            ("GET", "/trips/{tripId}/stops", "listTripStops"),
            ("POST", "/trips/{tripId}/stops", "createTripStop"),
            ("PATCH", "/trips/{tripId}/stops/{stopId}", "patchTripStop"),
            ("DELETE", "/trips/{tripId}/stops/{stopId}", "deleteTripStop"),
            ("POST", "/trips/{tripId}/days/{dayDate}/shift", "shiftTripDay"),
            (
                "POST",
                "/trips/{tripId}/stops/{stopId}/demote",
                "demoteTripStop",
            ),
            ("GET", "/trips/{tripId}/wishlist", "listTripWishlist"),
            ("POST", "/trips/{tripId}/wishlist", "createTripWishlistItem"),
            (
                "PATCH",
                "/trips/{tripId}/wishlist/{itemId}",
                "patchTripWishlistItem",
            ),
            (
                "DELETE",
                "/trips/{tripId}/wishlist/{itemId}",
                "deleteTripWishlistItem",
            ),
            (
                "POST",
                "/trips/{tripId}/wishlist/{itemId}/promote",
                "promoteTripWishlistItem",
            ),
            ("GET", "/trips/{tripId}/bookings", "listTripBookings"),
            ("POST", "/trips/{tripId}/bookings", "createTripBooking"),
            (
                "PATCH",
                "/trips/{tripId}/bookings/{bookingId}",
                "patchTripBooking",
            ),
            (
                "DELETE",
                "/trips/{tripId}/bookings/{bookingId}",
                "deleteTripBooking",
            ),
            ("GET", "/trips/{tripId}/expenses", "listTripExpenses"),
            ("POST", "/trips/{tripId}/expenses", "createTripExpense"),
            (
                "PATCH",
                "/trips/{tripId}/expenses/{expenseId}",
                "patchTripExpense",
            ),
            (
                "DELETE",
                "/trips/{tripId}/expenses/{expenseId}",
                "deleteTripExpense",
            ),
            ("GET", "/trips/{tripId}/settlement", "getTripSettlement"),
            ("GET", "/trips/{tripId}/tasks", "listTripTasks"),
            ("POST", "/trips/{tripId}/tasks", "createTripTask"),
            ("PATCH", "/trips/{tripId}/tasks/{taskId}", "patchTripTask"),
            ("DELETE", "/trips/{tripId}/tasks/{taskId}", "deleteTripTask"),
            ("GET", "/trips/{tripId}/packing", "listTripPackingItems"),
            ("POST", "/trips/{tripId}/packing", "createTripPackingItem"),
            (
                "PATCH",
                "/trips/{tripId}/packing/{itemId}",
                "patchTripPackingItem",
            ),
            (
                "DELETE",
                "/trips/{tripId}/packing/{itemId}",
                "deleteTripPackingItem",
            ),
            ("GET", "/trips/{tripId}/contacts", "listTripContacts"),
            ("POST", "/trips/{tripId}/contacts", "createTripContact"),
            (
                "PATCH",
                "/trips/{tripId}/contacts/{contactId}",
                "patchTripContact",
            ),
            (
                "DELETE",
                "/trips/{tripId}/contacts/{contactId}",
                "deleteTripContact",
            ),
            (
                "POST",
                "/trips/{tripId}/geo/parse-location",
                "parseTripLocation",
            ),
            (
                "POST",
                "/trips/{tripId}/geo/places-search",
                "searchTripPlaces",
            ),
            (
                "POST",
                "/trips/{tripId}/geo/compute-route",
                "computeTripRoute",
            ),
            ("GET", "/trips/{tripId}/geo/static-map", "getTripStaticMap"),
            ("GET", "/trips/{tripId}/export.gpx", "exportTripGpx"),
            ("GET", "/trips/{tripId}/export.geojson", "exportTripGeoJson"),
            ("GET", "/trips/{tripId}/export.ics", "exportTripIcs"),
            (
                "GET",
                "/appearances/{targetKind}/{targetId}",
                "getAppearance",
            ),
            (
                "PUT",
                "/appearances/{targetKind}/{targetId}",
                "putAppearance",
            ),
            (
                "DELETE",
                "/appearances/{targetKind}/{targetId}",
                "deleteAppearance",
            ),
            (
                "GET",
                "/appearances/{targetKind}/{targetId}/cover",
                "getAppearanceCover",
            ),
            (
                "PUT",
                "/appearances/{targetKind}/{targetId}/cover",
                "uploadAppearanceCover",
            ),
            ("POST", "/bookmarks/unfurl", "unfurlBookmark"),
        ]
    };
}

pub(super) use with_more_workspace_routes;

//! The trip of the sweep of [`super`]: one of everything a path of a trip names.

use serde_json::{Value, json};

use super::{Done as _, TripIds, World, text};
use crate::common::ROOT_WS;

impl World {
    /// One of everything a path of a trip names, made in `trip`.
    pub(super) async fn trip_fixtures(&self, trip: &str) -> TripIds {
        let client = &self.ts.client;
        let base = format!("{ROOT_WS}/trips/{trip}");
        let post = async |suffix: &str, body: Value| -> String {
            let res = client.post(&format!("{base}/{suffix}"), &body).await;
            res.check_done();
            text(&res.value(), "id")
        };
        let traveler = post("travelers", json!({"name": "Alex"})).await;
        let stop = post(
            "stops",
            json!({
                "dayDate": "2026-07-10",
                "title": "Trailhead",
                "arriveTime": "09:00",
                "departTime": "10:00",
                "lat": 36.1069,
                "lng": -112.1129
            }),
        )
        .await;
        let wishlist = post("wishlist", json!({"title": "Cafe"})).await;
        let booking = post(
            "bookings",
            json!({"bookingKind": "lodging", "provider": "Lodge"}),
        )
        .await;
        let expense = post(
            "expenses",
            json!({
                "expenseDate": "2026-07-10",
                "title": "Lunch",
                "amountMinor": 2500,
                "currency": "USD"
            }),
        )
        .await;
        let task = post("tasks", json!({"title": "Passport"})).await;
        let packing = post("packing", json!({"title": "Jacket"})).await;
        let contact = post(
            "contacts",
            json!({"name": "Ranger", "phone": "+1-555-0100"}),
        )
        .await;
        TripIds {
            traveler,
            stop,
            wishlist,
            booking,
            expense,
            task,
            packing,
            contact,
        }
    }
}

//! The trip of [`super`]'s fixtures: one of everything a trip's paths name.

use serde_json::{Value, json};

use crate::common::{ROOT_WS, UNKNOWN_ID};

use super::{Done as _, World, text};

#[derive(Debug, Clone)]
pub(super) struct TripIds {
    pub(super) traveler: String,
    pub(super) stop: String,
    pub(super) wishlist: String,
    pub(super) booking: String,
    pub(super) expense: String,
    pub(super) task: String,
    pub(super) packing: String,
    pub(super) contact: String,
}

impl TripIds {
    pub(super) fn unknown() -> Self {
        Self {
            traveler: UNKNOWN_ID.to_owned(),
            stop: UNKNOWN_ID.to_owned(),
            wishlist: UNKNOWN_ID.to_owned(),
            booking: UNKNOWN_ID.to_owned(),
            expense: UNKNOWN_ID.to_owned(),
            task: UNKNOWN_ID.to_owned(),
            packing: UNKNOWN_ID.to_owned(),
            contact: UNKNOWN_ID.to_owned(),
        }
    }
}

impl World {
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

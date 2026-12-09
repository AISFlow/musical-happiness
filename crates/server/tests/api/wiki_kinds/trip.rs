//! The trip of the sweep of [`super`]: one of everything a path of a trip names.

use serde_json::{Value, json};

use super::{Done as _, TripIds, World, said, text};
use crate::common::ROOT_WS;

impl World {
    /// One of everything a path of a trip names, made in `trip`.
    pub(super) async fn trip_fixtures(&self, trip: &str) -> TripIds {
        let client = &self.ts.client;
        let base = format!("{ROOT_WS}/trips/{trip}");
        let post = async |suffix: &str, body: Value| -> Value {
            let res = client.post(&format!("{base}/{suffix}"), &body).await;
            res.check_done();
            res.value()
        };
        let traveler = post("travelers", json!({"name": "Alex"})).await;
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
        let note = post("notes", json!({"title": "Canyon", "dayDate": "2026-07-10"})).await;
        let note_id = text(&note, "id");
        // A body written to the note is a version of it, as a page's is.
        client
            .patch(
                &format!("{base}/notes/{note_id}"),
                &json!({"readAt": note["updatedAt"], "body": said()}),
            )
            .await
            .check_ok();
        let comment = post(
            &format!("notes/{note_id}/comments"),
            json!({"body": said()}),
        )
        .await;
        TripIds {
            traveler: text(&traveler, "id"),
            expense: text(&expense, "id"),
            note: note_id,
            comment: text(&comment, "id"),
        }
    }
}

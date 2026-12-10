//! The trip of [`super`]'s fixtures: what a trip's paths name.

use serde_json::{Value, json};

use crate::common::{ROOT_WS, UNKNOWN_ID};

use super::{Done as _, World, said, text};

/// What a trip holds: a traveler, an expense, and a day's note with a body and a
/// comment of its own.
#[derive(Debug, Clone)]
pub(super) struct TripIds {
    pub(super) traveler: String,
    pub(super) expense: String,
    pub(super) note: String,
    pub(super) comment: String,
}

impl TripIds {
    pub(super) fn unknown() -> Self {
        Self {
            traveler: UNKNOWN_ID.to_owned(),
            expense: UNKNOWN_ID.to_owned(),
            note: UNKNOWN_ID.to_owned(),
            comment: UNKNOWN_ID.to_owned(),
        }
    }
}

impl World {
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

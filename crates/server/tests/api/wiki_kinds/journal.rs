//! An entry of a journal of the sweep of [`super`], with a body.

use serde_json::json;

use super::{Done as _, World, said, text};
use crate::common::ROOT_WS;

impl World {
    /// An entry of `journal` whose body says [`said`], made through the routes.
    pub(super) async fn journal_entry_with_body(&self, journal: &str) -> String {
        let client = &self.ts.client;
        let entries = format!("{ROOT_WS}/journals/{journal}/entries");
        let entry = client
            .post(
                &entries,
                &json!({"title": "a journal entry", "tags": ["lab"]}),
            )
            .await;
        entry.check_done();
        let entry = entry.value();
        let id = text(&entry, "id");
        client
            .patch(
                &format!("{entries}/{id}"),
                &json!({"readAt": entry["updatedAt"], "body": said()}),
            )
            .await
            .check_ok();
        id
    }
}

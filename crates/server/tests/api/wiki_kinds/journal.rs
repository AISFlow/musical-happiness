//! The journal of the sweep of [`super`], and an entry of it with a body.

use fvoci_model::ContainerKind;

use super::{World, said};
use crate::common::ROOT_WORKSPACE_ID;

impl World {
    /// A private journal of the root workspace, written to the store: no route makes one.
    pub(super) async fn seed_journal(&self) -> String {
        let user_id = self.ts.client.me().await.id;
        let mut journal = fvoci_model::Container {
            id: fvoci_model::new_id(),
            workspace_id: ROOT_WORKSPACE_ID.to_owned(),
            visibility: fvoci_model::ContainerVisibility::Private,
            kind: ContainerKind::Journal,
            title: "a journal".to_owned(),
            ..fvoci_model::Container::default()
        };
        self.ts
            .app
            .store()
            .insert_container_with_admin(&mut journal, &user_id)
            .await
            .expect("journal seeded");
        journal.id
    }

    /// An entry of `journal` whose body says [`said`], written to the store.
    pub(super) async fn journal_entry_with_body(&self, journal: &str) -> String {
        let user_id = self.ts.client.me().await.id;
        let body = fvoci_model::Body::parse(said()).expect("valid body");
        let new = fvoci_model::journal::NewJournalEntry {
            title: "a journal entry".to_owned(),
            recorded_at: Some(1_765_000_000_000),
            tags: vec!["lab".to_owned()],
            body,
        }
        .check_request(1_765_000_000_000)
        .expect("valid entry");
        let entry = self
            .ts
            .app
            .store()
            .create_journal_entry(
                journal,
                new,
                fvoci_model::journal::ENTRIES_PER_JOURNAL,
                &user_id,
            )
            .await
            .expect("journal entry seeded");
        entry.id
    }
}

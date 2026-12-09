//! Day One imports into a diary: an import merges into the entries of the days it was
//! told of, and one that finds an entry made on a day since it read the days writes
//! nothing, so that no editor's room of that entry is left behind the merge.

use fvoci_model::{Body, DiaryDate, DiaryMaking, ENTRIES_PER_DIARY};
use fvoci_store::personal_imports::{DiaryDayImport, DiaryImport};
use serde_json::json;

use crate::common;
use crate::diaries::{new_diary, written};

fn paragraph(text: &str) -> Body {
    let doc = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]});
    Body::parse(doc).expect("a body").expect("a body with text")
}

fn walk_on(day: &str) -> DiaryDayImport {
    DiaryDayImport {
        date: day.parse::<DiaryDate>().expect("a day"),
        fresh_body: paragraph("Walk."),
        append_body: paragraph("08:00 Walk."),
        weather: String::new(),
        place: String::new(),
    }
}

#[tokio::test]
async fn an_import_writes_nothing_onto_an_entry_made_since_it_read_the_days() {
    let test = common::setup().await;
    let user_id = common::user(&test, "importer").await;
    let (own, workspace_id) = common::in_own_space(&test, &user_id).await;
    let diary_id = own
        .create_diary(new_diary(&workspace_id), &user_id, DiaryMaking::Another)
        .await
        .expect("a diary is made in the space")
        .diary
        .id;
    // Made after the import read the days: the import names no entry of them.
    let entry = written(&own, &diary_id, "2026-05-01", &user_id).await;
    let days = vec![walk_on("2026-05-01"), walk_on("2026-05-02")];

    let unaware = own
        .import_diary_entries(&diary_id, days, &[], ENTRIES_PER_DIARY, &user_id, &[])
        .await
        .expect("the diary is read");
    let DiaryImport::Changed(days) = unaware else {
        panic!("an entry the import did not name is merged into: {unaware:?}");
    };
    assert_eq!(days.len(), 2, "the days come back to be read again with");
    let second = ["2026-05-02".to_owned()];
    let made = own
        .diary_entry_rooms_for_days(&diary_id, &second)
        .await
        .expect("the days are read");
    assert!(made.is_empty(), "nothing is written: {made:?}");

    let told = own
        .import_diary_entries(
            &diary_id,
            days,
            &[],
            ENTRIES_PER_DIARY,
            &user_id,
            &[entry.id],
        )
        .await
        .expect("the import is written");
    let DiaryImport::Stored(outcome) = told else {
        panic!("the import names the entry of every day it merges into: {told:?}");
    };
    assert_eq!(
        (outcome.created_entries, outcome.merged_entries),
        (1, 1),
        "{outcome:?}"
    );
}

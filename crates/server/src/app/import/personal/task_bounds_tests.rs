//! What the task importers hold of an export made to hurt them: tasks and check items
//! past their caps are refused while the JSON is read, notes past theirs are counted and
//! said, a column's name is kept once at its cap, and a checklist fits the card it is on.

use fvoci_model::BODY_MAX_NODES;

use super::BoardDraft;
use super::tasks::{MAX_NOTES, MAX_TASKS, convert_tasks_bytes};
use super::tasks_wire::MAX_CHECK_ITEMS;
use crate::app::import::summary::{BundleLimits, ImportFormat};
use crate::error::{AppError, Reason};

fn tasks(text: &str, name: &str, format: ImportFormat) -> Result<BoardDraft, AppError> {
    convert_tasks_bytes(text.as_bytes(), name, format, &BundleLimits::default())
}

/// `count` objects with no title, comma-separated.
fn untitled(count: usize) -> String {
    vec!["{}"; count].join(",")
}

#[test]
fn a_json_export_is_refused_at_its_task_cap_however_its_tasks_are_held() {
    // One past the cap, none with a title, then JSON that never ends: read whole before
    // counting, the file is refused as invalid (400); counted as read, at the cap (413).
    let past = untitled(MAX_TASKS + 1);
    let tail = ",{\"title\":\"never closed";
    let exports = [
        (format!("[{past}{tail}"), ImportFormat::Todoist),
        (
            format!("{{\"items\":[{{\"content\":\"a\",\"children\":[{past}{tail}"),
            ImportFormat::Todoist,
        ),
        (format!("{{\"tasks\":[{past}{tail}"), ImportFormat::Ticktick),
        (
            format!("{{\"lists\":[{{\"tasks\":[{past}{tail}"),
            ImportFormat::MsTodo,
        ),
        (
            format!("{{\"value\":[{{\"title\":\"a\",\"steps\":[{past}{tail}"),
            ImportFormat::MsTodo,
        ),
    ];
    for (json, format) in exports {
        let error = tasks(&json, "tasks.json", format).expect_err("past the task cap");
        assert_eq!(error.status(), 413, "{format}: {error}");
        assert_eq!(
            error.reason(),
            Some(Reason::ArchiveTooLarge),
            "{format}: {error}"
        );
    }

    let items = untitled(MAX_CHECK_ITEMS + 1);
    let json = format!("{{\"tasks\":[{{\"title\":\"a\",\"items\":[{items}{tail}");
    let error = tasks(&json, "tasks.json", ImportFormat::Ticktick).expect_err("past the items");
    assert_eq!(error.status(), 413, "{error}");
    assert!(error.to_string().contains("checklist items"), "{error}");

    // At the cap, the export is read.
    let json = format!("[{}]", vec!["{\"content\":\"t\"}"; MAX_TASKS].join(","));
    let draft = tasks(&json, "tasks.json", ImportFormat::Todoist).expect("at the cap");
    assert_eq!(draft.cards.len(), MAX_TASKS);
}

#[test]
fn notes_past_their_cap_are_counted_and_said_not_kept() {
    let past = 3;
    let mut csv =
        String::from("TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR\ntask,Plan,,1,1,\n");
    for _ in 0..MAX_NOTES + past {
        csv.push_str("note,x,,,,\n");
    }
    let json = format!(
        "{{\"items\":[{{\"id\":\"1\",\"content\":\"Plan\"}}],\"notes\":[{}]}}",
        vec!["{\"item_id\":\"1\",\"content\":\"x\"}"; MAX_NOTES + past].join(",")
    );
    for (text, name) in [(csv, "Project.csv"), (json, "todoist.json")] {
        let draft = tasks(&text, name, ImportFormat::Todoist).expect("an export");
        assert_eq!(draft.comments.len(), MAX_NOTES, "{name}");
        let said = format!("{past} notes past the first {MAX_NOTES}");
        assert!(
            draft
                .summary
                .warnings
                .iter()
                .any(|w| w.reason.contains(&said)),
            "{name}: {:?}",
            draft.summary.warnings
        );
    }
}

#[test]
fn a_column_name_is_kept_at_200_characters_for_every_task_it_holds() {
    let name = "가".repeat(10_000);
    let json = format!(
        "{{\"projects\":[{{\"id\":\"p\",\"name\":\"{name}\"}}],\"items\":[{}]}}",
        (0..3)
            .map(|idx| format!("{{\"content\":\"t{idx}\",\"project_id\":\"p\"}}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let draft = tasks(&json, "todoist.json", ImportFormat::Todoist).expect("an export");
    let kept = "가".repeat(200);
    assert!(draft.columns.contains(&kept), "{:?}", draft.columns.len());
    for card in &draft.cards {
        assert_eq!(
            card.column.as_deref(),
            Some(kept.as_str()),
            "{}",
            card.title
        );
    }
}

#[test]
fn a_checklist_is_cut_to_the_room_its_description_leaves_on_the_card() {
    // A description of 1,000 list items (3,001 nodes) and as many check items as fit a
    // card with one top-level node before it: counted whole, the checklist is cut.
    let desc = "- a\\n".repeat(1_000);
    let items = vec!["{\"title\":\"x\"}"; (BODY_MAX_NODES - 5) / 3].join(",");
    let json =
        format!("{{\"tasks\":[{{\"title\":\"Long\",\"desc\":\"{desc}\",\"items\":[{items}]}}]}}");
    let draft = tasks(&json, "ticktick.json", ImportFormat::Ticktick).expect("the card fits");
    let body = draft.cards[0].body.as_ref().expect("a body");
    assert!(body.node_count() <= BODY_MAX_NODES, "{}", body.node_count());
    assert!(
        draft
            .summary
            .warnings
            .iter()
            .any(|w| w.reason.contains("checklist items past the first")),
        "{:?}",
        draft.summary.warnings
    );
}

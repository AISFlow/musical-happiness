//! The tree of an export's tasks, as deep and as tangled as the file makes it: every task
//! is imported, within the card depth, with no recursion as deep as the file's chains.

use std::collections::HashMap;
use std::fmt::Write as _;

use fvoci_model::MAX_CARD_DEPTH;

use super::BoardDraft;
use super::tasks::{MAX_TASKS, convert_tasks_bytes};
use crate::app::import::summary::{BundleLimits, ImportFormat};

/// A `TickTick` backup of these `(taskId, parentId)` tasks.
fn ticktick(tasks: &[(String, String)]) -> BoardDraft {
    let mut csv = String::from(concat!(
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",\"Is All Day\",",
        "\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",\"Status\",",
        "\"Created Time\",\"Completed Time\",\"Order\",\"Timezone\",\"Is Floating\",",
        "\"Column Name\",\"View Mode\",\"taskId\",\"parentId\"\n",
    ));
    for (key, parent) in tasks {
        writeln!(
            csv,
            "\"Work\",\"Sprint\",\"{key}\",\"TEXT\",\"\",\"\",\"false\",\"\",\"\",\"\",\"\",\
             \"0\",\"0\",\"\",\"\",\"0\",\"\",\"false\",\"\",\"list\",\"{key}\",\"{parent}\""
        )
        .expect("write to a string");
    }
    convert_tasks_bytes(
        csv.as_bytes(),
        "ticktick.csv",
        ImportFormat::Ticktick,
        &BundleLimits::default(),
    )
    .expect("the tasks are imported")
}

/// The depth of each card, its parents first: a card's parent comes before it.
fn depths(draft: &BoardDraft) -> Vec<usize> {
    let position: HashMap<&str, usize> = draft
        .cards
        .iter()
        .enumerate()
        .map(|(at, card)| (card.temp_id.as_str(), at))
        .collect();
    let mut depth = Vec::with_capacity(draft.cards.len());
    for (at, card) in draft.cards.iter().enumerate() {
        let parent = card.parent_temp_id.as_deref().map(|id| position[id]);
        assert!(
            parent.is_none_or(|parent| parent < at),
            "{} after its card",
            card.title
        );
        depth.push(parent.map_or(1, |parent: usize| depth[parent] + 1));
    }
    depth
}

/// A stack a quarter of a blocking thread's (2 MiB): what the walk of a chain needs does
/// not grow with the chain, so a chain as long as an export holds is read in it.
const SMALL_STACK: usize = 512 * 1024;

#[test]
fn a_chain_of_parents_as_long_as_an_export_holds_is_imported_within_the_card_depth() {
    // Each task the child of the next: the chain is as deep as the file is long.
    let tasks: Vec<(String, String)> = (0..MAX_TASKS)
        .map(|idx| {
            let parent = if idx + 1 < MAX_TASKS {
                format!("t{}", idx + 1)
            } else {
                String::new()
            };
            (format!("t{idx}"), parent)
        })
        .collect();
    let draft = std::thread::Builder::new()
        .stack_size(SMALL_STACK)
        .spawn(move || ticktick(&tasks))
        .expect("a thread")
        .join()
        .expect("the chain is read on a small stack");
    assert_eq!(draft.cards.len(), MAX_TASKS, "every task is a card");
    let most = usize::try_from(MAX_CARD_DEPTH).expect("a small depth");
    let deepest = depths(&draft).into_iter().max();
    assert_eq!(deepest, Some(most), "the chain is folded at the card depth");
}

#[test]
fn tasks_whose_parents_lead_back_to_them_are_imported_with_no_cycle() {
    let task = |key: &str, parent: &str| (key.to_owned(), parent.to_owned());
    let draft = ticktick(&[
        task("a", "b"),
        task("b", "a"),
        task("self", "self"),
        task("child", "a"),
    ]);
    assert_eq!(draft.cards.len(), 4, "every task is a card");
    let depth = depths(&draft);
    assert!(depth.iter().all(|&d| d <= 3), "{depth:?}");
    let out_of_cycle = draft
        .summary
        .warnings
        .iter()
        .filter(|warning| warning.reason.contains("lead back"))
        .count();
    assert_eq!(
        out_of_cycle, 2,
        "one of a and b, and self: {:?}",
        draft.summary.warnings
    );
}

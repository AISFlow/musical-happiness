//! One entry past its bounds or unreadable costs that entry, left out and told, not the
//! import: a description or comment past the bytes or nodes a body holds (as JSON, CSV
//! or Markdown), and an issue without a key. And the rows of an Asana export that are
//! sections are only those that are nothing else, and a maximal export makes no more
//! items than an import takes.

use std::fmt::Write as _;

use fvoci_model::BODY_MAX_NODES;
use serde_json::{Value, json};

use super::super::text::MOST_TEXT_BYTES;
use super::super::{MAX_ISSUES, MAX_ITEMS, convert_export};
use super::{card, comments_of, convert, limits, option_label, property, value};
use crate::app::import::staged::StagedArchive;
use crate::app::import::summary::ImportFormat;
use crate::error::ErrorKind;

/// What the summary tells was left out, as `(item, reason)`.
fn skipped(archive: &StagedArchive) -> Vec<(&str, &str)> {
    archive
        .summary
        .skipped
        .iter()
        .map(|entry| (entry.item.as_str(), entry.reason.as_str()))
        .collect()
}

fn told(archive: &StagedArchive, item: &str, reason: &str) -> bool {
    skipped(archive)
        .iter()
        .any(|(told, why)| *told == item && why.contains(reason))
}

#[test]
fn a_json_text_past_its_bounds_or_an_issue_without_a_key_is_left_out_and_told() {
    let long = "x".repeat(MOST_TEXT_BYTES + 1);
    // More nodes than twice what a body holds.
    let rules = vec![json!({"type": "rule"}); 2 * BODY_MAX_NODES + 1];
    let export = json!({"issues": [
        {"key": "K-1", "fields": {"summary": "Long", "description": long}},
        {"key": "K-2", "fields": {"summary": "Many", "description": {"type": "doc", "content": rules}}},
        {"key": "K-3", "fields": {"summary": "Talked", "comment": {"comments": [{"body": long}, {"body": "kept"}]}}},
        {"fields": {"summary": "Keyless"}},
        {"key": "K-4", "fields": {"summary": "Fine", "description": "fine"}},
    ]});
    let archive = convert(ImportFormat::Jira, &export.to_string());
    assert!(card(&archive, "Long").body.is_none() && card(&archive, "Many").body.is_none());
    assert!(card(&archive, "Fine").body.is_some());
    assert_eq!(comments_of(&archive, card(&archive, "Talked")).len(), 1);
    assert!(told(
        &archive,
        "K-1",
        "its description is left out: it is more than"
    ));
    assert!(told(&archive, "K-2", "nodes, more than a body holds"));
    assert!(told(&archive, "K-3", "a comment is left out"));
    assert!(
        told(&archive, "Keyless", "has no `key`"),
        "{:?}",
        skipped(&archive)
    );
    // An export none of whose issues has a key is none of the shapes read.
    let keyless = json!([{"title": "One"}, {"title": "Two"}]).to_string();
    let error = convert_export(ImportFormat::Github, keyless.as_bytes(), &limits())
        .expect_err("no issue has a number");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
    assert!(
        error.to_string().contains("no issue has a `number`"),
        "{error}"
    );
}

#[test]
fn a_csv_or_markdown_text_past_its_bounds_is_left_out_and_told() {
    let long = "x".repeat(MOST_TEXT_BYTES + 1);
    let csv = format!(
        "Issue key,Summary,Description,Comment\nK-1,One,{long},{long}\nK-2,Two,fine,kept\n"
    );
    let archive = convert(ImportFormat::Jira, &csv);
    let one = card(&archive, "One");
    assert!(one.body.is_none() && comments_of(&archive, one).is_empty());
    assert_eq!(comments_of(&archive, card(&archive, "Two")).len(), 1);
    assert!(told(&archive, "K-1", "its description is left out"));
    assert!(told(&archive, "K-1", "a comment is left out"));
    // Markdown that makes more nodes than a body holds: two for each paragraph.
    let body = "a\n\n".repeat(BODY_MAX_NODES / 2 + 1);
    let issues = json!([
        {"number": 1, "title": "Big", "body": body},
        {"number": 2, "title": "Small", "body": "small"},
    ]);
    let archive = convert(ImportFormat::Github, &issues.to_string());
    assert!(card(&archive, "Big").body.is_none() && card(&archive, "Small").body.is_some());
    assert!(
        told(&archive, "#1", "its description is left out"),
        "{:?}",
        skipped(&archive)
    );
}

#[test]
fn an_asana_row_ending_in_a_colon_is_a_section_only_where_it_is_nothing_else() {
    let csv = "Task ID,Name,Assignee,Notes\n\
        1,Backlog:,,\n\
        2,Follow up:,Kim,\n\
        3,Write docs,,\n\
        ,Done:,,\n\
        4,Ship,,\n";
    let archive = convert(ImportFormat::Asana, csv);
    let status = property(&archive, "Status");
    let column = |title: &str| {
        let id: &Value = value(card(&archive, title), status).expect("a status");
        option_label(status, id)
    };
    assert_eq!(
        column("Follow up:"),
        "Backlog",
        "a row with an assignee is a task"
    );
    assert_eq!(column("Write docs"), "Backlog");
    assert_eq!(column("Ship"), "Done");
    assert_eq!(
        skipped(&archive)
            .iter()
            .map(|(item, _)| *item)
            .collect::<Vec<_>>(),
        ["Backlog:"],
        "a section row with a task ID is told"
    );
}

#[test]
fn a_maximal_export_makes_no_more_items_than_an_import_takes() {
    // As many issues as are read, each with a day and five comments: as many comments as
    // are read, and a Gantt view besides the Kanban.
    let mut csv =
        String::from("Issue key,Summary,Due date,Comment,Comment,Comment,Comment,Comment\n");
    for at in 0..MAX_ISSUES {
        writeln!(csv, "K-{at},Issue {at},2024-06-03,a,b,c,d,e").expect("a String takes any text");
    }
    let archive = convert(ImportFormat::Jira, &csv);
    let items: usize = archive
        .containers
        .iter()
        .map(|container| 1 + container.blocks.len() + container.files.len())
        .sum();
    assert_eq!(items, MAX_ITEMS, "the board, its cards, comments and views");
}

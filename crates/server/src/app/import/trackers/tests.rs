//! The trackers' readers and the board they make: Jira CSV (repeated columns, wiki
//! markup, comments) and JSON (ADF, links, custom fields), Linear, GitHub Issues and
//! Asana; parents, "is blocked by" relations without loops, the limits, and exports
//! of other shapes refused.

use std::fmt::Write as _;

use fvoci_model::{
    Block, BlockType, CARD_VALUES_FIELD, CardPropertyDefinition, MAX_CARD_DEPTH, PropertyType,
};
use serde_json::{Value, json};

use super::adf::RichText;
use super::jira_markup::jira_to_markdown;
use super::text::{parse_day, parse_millis};
use super::{TrackerLimits, convert_export};
use crate::app::import::staged::StagedArchive;
use crate::app::import::summary::{BundleLimits, ImportFormat, ImportWarningCode};
use crate::error::ErrorKind;

mod bounds;
mod heap;
mod left_out;

fn limits() -> TrackerLimits {
    TrackerLimits::of(&BundleLimits::default())
}

fn convert(format: ImportFormat, text: &str) -> StagedArchive {
    convert_export(format, text.as_bytes(), &limits()).expect("converted")
}

fn property<'a>(archive: &'a StagedArchive, name: &str) -> &'a CardPropertyDefinition {
    archive.containers[0]
        .container
        .card_properties
        .iter()
        .find(|definition| definition.name == name)
        .unwrap_or_else(|| panic!("no property {name}"))
}

/// The card of the issue titled `title`: its title, after the issue's key.
fn card<'a>(archive: &'a StagedArchive, title: &str) -> &'a Block {
    archive.containers[0]
        .blocks
        .iter()
        .find(|block| {
            block.block_type == BlockType::Card
                && (block.title == title || block.title.ends_with(&format!(" {title}")))
        })
        .unwrap_or_else(|| panic!("no card {title}"))
}

fn value<'a>(block: &'a Block, property: &CardPropertyDefinition) -> Option<&'a Value> {
    block.fields.get(CARD_VALUES_FIELD)?.get(&property.id)
}

fn option_label(property: &CardPropertyDefinition, id: &Value) -> String {
    property
        .options
        .iter()
        .find(|option| Some(option.id.as_str()) == id.as_str())
        .map_or_else(String::new, |option| option.label.clone())
}

fn comments_of<'a>(archive: &'a StagedArchive, card: &Block) -> Vec<&'a Block> {
    archive.containers[0]
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Comment && block.parent_id == card.id)
        .collect()
}

fn body_text(block: &Block) -> String {
    serde_json::to_string(&block.body).expect("body")
}

fn predecessors(block: &Block, relation: &CardPropertyDefinition) -> Vec<String> {
    value(block, relation)
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |links| {
            links
                .iter()
                .filter_map(|link| link.get("card").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
}

const JIRA_CSV: &str = "Summary,Issue key,Issue id,Issue Type,Status,Priority,Assignee,Labels,Labels,Due date,Custom field (Start date),Parent,Inward issue link (Blocks),Outward issue link (Blocks),Description,Comment,Comment,Project name\n\
Epic one,DEV-1,1001,Epic,To Do,High,,,,,,,,,,,,Developer Portal\n\
Build API,DEV-2,1002,Story,In Progress,Medium,Alice Kim,backend,api,15/Jun/24,03/Jun/24,DEV-1,,DEV-3,\"h2. Goal\n{code:java}int x = 1;{code}\n{info}Read *this*{info}\",\"31/Mar/24 6:49 AM;bob;Looks *good*\",\"01/Apr/24 9:00 AM;carol;Second\",Developer Portal\n\
Ship UI,DEV-3,1003,Story,Done,Low,,frontend,,,,,DEV-2,,,,,Developer Portal\n";

#[test]
fn jira_csv_makes_a_board_with_keys_parents_relations_and_comments() {
    let archive = convert(ImportFormat::Jira, JIRA_CSV);
    let board = &archive.containers[0];
    assert_eq!(board.container.title, "Developer Portal");
    let key = property(&archive, "Issue Key");
    assert_eq!(key.property_type, PropertyType::Text);
    let status = property(&archive, "Status");
    let labels: Vec<&str> = status
        .options
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(labels, ["To Do", "In Progress", "Done"]);
    let epic = card(&archive, "Epic one");
    let api = card(&archive, "Build API");
    let ui = card(&archive, "Ship UI");
    assert_eq!(value(api, key), Some(&json!("DEV-2")));
    assert_eq!(api.parent_id, epic.id);
    assert_eq!(
        option_label(status, value(api, status).expect("status")),
        "In Progress"
    );
    let label_property = property(&archive, "Labels");
    assert_eq!(
        value(api, label_property)
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );
    let dates = property(&archive, "Dates");
    assert_eq!(
        value(api, dates),
        Some(&json!({"from": "2024-06-03", "to": "2024-06-15"}))
    );
    let relation = property(&archive, "Blocked by");
    assert_eq!(predecessors(ui, relation), [api.id.as_str()]);
    assert_eq!(predecessors(api, relation), Vec::<String>::new());
    let description = body_text(api);
    assert!(
        description.contains("codeBlock") && description.contains("int x = 1;"),
        "{description}"
    );
    assert!(description.contains("callout"), "{description}");
    let comments = comments_of(&archive, api);
    assert_eq!(comments.len(), 2);
    let first = body_text(comments[0]);
    assert!(
        first.contains("가져옴: bob · 2024-03-31 06:49 UTC") && first.contains("good"),
        "{first}"
    );
    let second = body_text(comments[1]);
    assert!(
        second.contains("가져옴: carol · 2024-04-01 09:00 UTC"),
        "{second}"
    );
    let views: Vec<&Block> = board
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::View)
        .collect();
    assert_eq!(views.len(), 2, "a Kanban and a Gantt view");
    let gantt = views
        .iter()
        .find(|view| view.fields.get("viewType") == Some(&json!("gantt")))
        .expect("gantt");
    assert_eq!(
        gantt.fields.get("dependencyPropertyId"),
        Some(&json!(relation.id))
    );
}

#[test]
fn jira_json_reads_adf_links_and_custom_fields() {
    let search = json!({
        "names": {"customfield_10015": "Start date", "customfield_10014": "Epic Link"},
        "issues": [
            {"key": "OPS-1", "id": "1", "fields": {"summary": "Epic", "issuetype": {"name": "Epic"},
                "status": {"name": "Backlog"}, "project": {"name": "Ops"}}},
            {"key": "OPS-2", "id": "2", "fields": {
                "summary": "Rotate keys", "status": {"name": "In Review"}, "priority": {"name": "Highest"},
                "labels": ["security"], "duedate": "2024-07-01", "customfield_10015": "2024-06-20",
                "customfield_10014": "OPS-1", "assignee": {"displayName": "Dana"},
                "description": {"type": "doc", "version": 1, "content": [
                    {"type": "panel", "attrs": {"panelType": "warning"}, "content": [
                        {"type": "paragraph", "content": [{"type": "text", "text": "Careful", "marks": [{"type": "strong"}]}]}]},
                    {"type": "codeBlock", "attrs": {"language": "bash"}, "content": [{"type": "text", "text": "echo hi"}]}]},
                "issuelinks": [{"type": {"name": "Blocks", "inward": "is blocked by", "outward": "blocks"},
                    "inwardIssue": {"key": "OPS-3"}}],
                "comment": {"comments": [{"author": {"displayName": "Eve"}, "created": "2024-06-21T10:00:00.000+0900",
                    "body": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "On it"}]}]}}]}
            }},
            {"key": "OPS-3", "id": "3", "fields": {"summary": "Audit", "status": {"name": "Done"}}}
        ]
    });
    let archive = convert(ImportFormat::Jira, &search.to_string());
    assert_eq!(archive.containers[0].container.title, "Ops");
    let rotate = card(&archive, "Rotate keys");
    let epic = card(&archive, "Epic");
    let audit = card(&archive, "Audit");
    assert_eq!(rotate.parent_id, epic.id, "the epic link is the parent");
    let dates = property(&archive, "Dates");
    assert_eq!(
        value(rotate, dates),
        Some(&json!({"from": "2024-06-20", "to": "2024-07-01"}))
    );
    let relation = property(&archive, "Blocked by");
    assert_eq!(predecessors(rotate, relation), [audit.id.as_str()]);
    let description = body_text(rotate);
    assert!(
        description.contains("callout") && description.contains("echo hi"),
        "{description}"
    );
    let comments = comments_of(&archive, rotate);
    let comment = body_text(comments[0]);
    assert!(
        comment.contains("가져옴: Eve · 2024-06-21 01:00 UTC"),
        "{comment}"
    );
}

/// An ADF paragraph of `text`.
fn para(text: &str) -> Value {
    json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
}

fn item(content: &[Value]) -> Value {
    json!({"type": "listItem", "content": content})
}

fn cell_of(content: &[Value]) -> Value {
    json!({"type": "tableCell", "content": content})
}

#[test]
fn an_ordinary_adf_document_is_written_as_markdown_reads_it() {
    let hard_break = json!({"type": "paragraph", "content": [
        {"type": "text", "text": "a|b"}, {"type": "hardBreak"}, {"type": "text", "text": "c"}]});
    let code = json!({"type": "codeBlock", "attrs": {"language": "rust"},
        "content": [{"type": "text", "text": "fn a() {}\n\nfn b() {}\n"}]});
    let doc = json!({"type": "doc", "content": [
        {"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": "Goal"}]},
        {"type": "bulletList", "content": [
            item(&[para("first"), para("second"), json!({"type": "bulletList", "content": [item(&[para("nested")])]})]),
            item(&[para("code below"), code]),
            item(&[json!({"type": "blockquote", "content": [para("quoted first")]}), para("after")]),
        ]},
        {"type": "blockquote", "content": [para("q one"), para("q two"),
            {"type": "bulletList", "content": [item(&[para("in quote")])]}]},
        {"type": "panel", "attrs": {"panelType": "warning"}, "content": [para("careful")]},
        {"type": "panel", "attrs": {"panelType": "info"}, "content": []},
        {"type": "expand", "attrs": {"title": "More (details)"}, "content": [{"type": "table", "content": [
            {"type": "tableRow", "content": [cell_of(&[para("h1")]), cell_of(&[para("h2")]), cell_of(&[para("h3")])]},
            {"type": "tableRow", "content": [cell_of(&[]), cell_of(&[hard_break]), cell_of(&[para("x")])]},
            {"type": "tableRow", "content": [cell_of(&[para("short")])]},
        ]}]},
        {"type": "taskList", "content": [
            {"type": "taskItem", "attrs": {"state": "DONE"}, "content": [{"type": "text", "text": "done"}]},
            {"type": "taskItem", "attrs": {"state": "TODO"}, "content": [{"type": "text", "text": "todo"}]},
        ]},
        {"type": "paragraph", "content": [
            {"type": "text", "text": "bold link", "marks": [{"type": "strong"}, {"type": "em"},
                {"type": "link", "attrs": {"href": "https://x.y/z"}}]},
            {"type": "text", "text": " "},
            {"type": "text", "text": "a`b", "marks": [{"type": "code"}]},
            {"type": "hardBreak"},
            {"type": "mention", "attrs": {"text": "@Kim"}},
            {"type": "text", "text": " "},
            {"type": "emoji", "attrs": {"shortName": ":smile:", "text": ""}},
            {"type": "status", "attrs": {"text": "IN PROGRESS"}},
            {"type": "date", "attrs": {"timestamp": "1717372800000"}},
        ]},
        {"type": "rule"},
        {"type": "orderedList", "content": [item(&[para("one")]), item(&[para("two")])]},
        {"type": "mediaSingle", "content": [{"type": "media"}]},
        {"type": "blockCard", "attrs": {"url": "https://x.y/block"}},
    ]});
    let text: RichText = serde_json::from_str(&doc.to_string()).expect("an ADF document");
    let written = text.to_markdown(limits().deadline).expect("converted");
    let expected = "## Goal\n\n\
        - first\n\n    second\n\n    - nested\n\
        - code below\n\n    ```rust\n    fn a() {}\n\n    fn b() {}\n    ```\n\
        - > quoted first\n\n    after\n\n\
        > q one\n>\n> q two\n>\n> - in quote\n\n\
        > [!WARNING]\n> careful\n\n\
        > [!NOTE]\n\n\
        <details>\n<summary>More \\(details\\)</summary>\n\n\
        | h1 | h2 | h3 |\n| --- | --- | --- |\n|  | a\\|b c | x |\n| short |\n\n</details>\n\n\
        - [x] done\n- [ ] todo\n\n\
        [***bold link***](<https://x.y/z>) `` a`b ``\\\n\\@Kim \\:smile\\:IN PROGRESS2024-06-03\n\n\
        ---\n\n1. one\n1. two\n\n<https://x.y/block>";
    assert_eq!(written, expected);
}

#[test]
fn linear_csv_and_json_read_their_shapes() {
    let csv = "ID,Team,Title,Description,Status,Priority,Labels,Assignee,Due Date,Parent issue\n\
               ENG-1,Engineering,Parent,,Todo,High,\"bug, ui\",,,\n\
               ENG-2,Engineering,Child,**bold**,In Progress,Urgent,,Kim,2024-08-01,ENG-1\n";
    let archive = convert(ImportFormat::Linear, csv);
    assert_eq!(
        card(&archive, "Child").parent_id,
        card(&archive, "Parent").id
    );
    assert!(body_text(card(&archive, "Child")).contains("bold"));
    let json = json!({"data": {"issues": {"nodes": [
        {"identifier": "ENG-5", "title": "Blocker", "state": {"name": "Todo"}, "priority": 1,
         "relations": {"nodes": [{"type": "blocks", "relatedIssue": {"identifier": "ENG-6"}}]}},
        {"identifier": "ENG-6", "title": "Blocked", "state": {"name": "Backlog"}, "priority": 0,
         "comments": {"nodes": [{"body": "Waiting", "user": {"name": "Lee"}, "createdAt": "2024-01-01T00:00:00Z"}]}}
    ]}}});
    let archive = convert(ImportFormat::Linear, &json.to_string());
    let relation = property(&archive, "Blocked by");
    assert_eq!(
        predecessors(card(&archive, "Blocked"), relation),
        [card(&archive, "Blocker").id.clone()]
    );
    let priority = property(&archive, "Priority");
    let urgent = value(card(&archive, "Blocker"), priority).expect("priority");
    assert_eq!(option_label(priority, urgent), "Urgent");
}

#[test]
fn github_issues_keep_numbers_labels_and_milestones() {
    let issues = json!([
        {"number": 412, "title": "Crash on start", "body": "> [!WARNING]\n> Boom", "state": "OPEN",
         "labels": [{"name": "bug"}, {"name": "priority: high"}], "milestone": {"title": "v1", "dueOn": "2024-09-30T00:00:00Z"},
         "assignees": [{"login": "octo"}], "url": "https://github.com/acme/app/issues/412",
         "comments": [{"author": {"login": "hubot"}, "body": "Repro?", "createdAt": "2024-09-01T00:00:00Z"}]},
        {"number": 413, "title": "A pull request", "state": "OPEN", "pull_request": {"url": "x"}},
        {"number": 414, "title": "Sub task", "state": "CLOSED", "stateReason": "NOT_PLANNED", "parent": {"number": 412},
         "blockedBy": [412]}
    ]);
    let archive = convert(ImportFormat::Github, &issues.to_string());
    assert_eq!(archive.containers[0].container.title, "acme/app");
    let crash = card(&archive, "Crash on start");
    let key = property(&archive, "Issue Key");
    assert_eq!(value(crash, key), Some(&json!("#412")));
    let priority = property(&archive, "Priority");
    assert_eq!(
        option_label(priority, value(crash, priority).expect("priority")),
        "high"
    );
    let sub = card(&archive, "Sub task");
    assert_eq!(sub.parent_id, crash.id);
    let status = property(&archive, "Status");
    assert_eq!(
        option_label(status, value(sub, status).expect("status")),
        "Closed (not planned)"
    );
    assert!(
        archive.containers[0]
            .blocks
            .iter()
            .all(|block| block.title != "A pull request"),
        "pull requests are left out"
    );
    let error = convert_export(ImportFormat::Github, b"number,title\n1,x\n", &limits())
        .expect_err("CSV is refused");
    assert_eq!(error.kind(), ErrorKind::BadRequest);
}

#[test]
fn asana_csv_sections_parents_and_dependencies() {
    let csv = "Task ID,Created At,Completed At,Last Modified,Name,Section/Column,Assignee,Assignee Email,Start Date,Due Date,Tags,Notes,Projects,Parent task,Blocked By (Dependencies),Blocking (Dependencies)\n\
               1,2024-01-01,,2024-01-02,Design,Doing,Kim,,2024-02-01,2024-02-10,\"ux, web\",\"Line one\nLine two\",Website,,,\n\
               2,2024-01-01,2024-01-05,2024-01-05,Mockups,Done,,,,,,,Website,Design,,3\n\
               3,2024-01-01,,2024-01-02,Build,To do,,,,,,,Website,,2,\n";
    let archive = convert(ImportFormat::Asana, csv);
    assert_eq!(archive.containers[0].container.title, "Website");
    let design = card(&archive, "Design");
    let mockups = card(&archive, "Mockups");
    let build = card(&archive, "Build");
    assert_eq!(mockups.parent_id, design.id, "the parent task is named");
    let relation = property(&archive, "Blocked by");
    assert_eq!(predecessors(build, relation), [mockups.id.as_str()]);
    let status = property(&archive, "Status");
    assert_eq!(
        option_label(status, value(design, status).expect("status")),
        "Doing"
    );
    let notes = body_text(design);
    assert!(
        notes.contains("Line one") && notes.contains("Line two"),
        "{notes}"
    );

    let json = json!({"data": [
        {"gid": "11", "name": "Plan", "completed": false, "memberships": [{"section": {"name": "Now"}, "project": {"name": "Roadmap"}}],
         "custom_fields": [{"name": "Priority", "display_value": "High"}], "dependents": [{"gid": "12"}],
         "stories": [{"type": "comment", "text": "First!", "created_by": {"name": "Ann"}, "created_at": "2024-03-01T00:00:00Z"},
                     {"type": "system", "text": "changed the due date"}]},
        {"gid": "12", "name": "Do", "completed": true}
    ]});
    let archive = convert(ImportFormat::Asana, &json.to_string());
    assert_eq!(archive.containers[0].container.title, "Roadmap");
    let relation = property(&archive, "Blocked by");
    assert_eq!(
        predecessors(card(&archive, "Do"), relation),
        [card(&archive, "Plan").id.clone()]
    );
    let comments = comments_of(&archive, card(&archive, "Plan"));
    assert_eq!(comments.len(), 1, "only comment stories are comments");
}

#[test]
fn api_json_of_nulls_numbers_and_lists_reads() {
    // What the APIs write of fields left empty: `null`, empty lists, counts, flags,
    // and custom fields of every JSON type.
    let jira = json!({"expand": "names", "startAt": 0, "total": 1, "names": {"customfield_10016": "Story points"},
        "issues": [{"key": "OPS-9", "id": "9", "fields": {"summary": "Bare", "description": null,
            "assignee": null, "priority": null, "duedate": null, "parent": null, "labels": [],
            "status": {"name": "To Do", "statusCategory": {"id": 2}}, "project": {"name": "Ops"},
            "customfield_10016": 3.0, "customfield_10020": [{"id": 1, "name": "Sprint 1"}],
            "customfield_10021": null, "customfield_10022": true, "customfield_10023": {"value": "A"},
            "comment": {"comments": [], "total": 0}, "issuelinks": [], "votes": {"votes": 0, "hasVoted": false}}},
            {"key": "OPS-10", "fields": null}]});
    let archive = convert(ImportFormat::Jira, &jira.to_string());
    assert_eq!(card(&archive, "Bare").body, None);
    let github = json!([{"number": 1, "title": "Rest", "body": null, "state": "open", "state_reason": null,
        "labels": ["bug"], "milestone": null, "assignee": null, "assignees": [], "comments": 0,
        "locked": false, "score": 1.0, "closed_at": null, "user": {"login": "octo"},
        "html_url": "https://github.com/acme/app/issues/1", "reactions": {"total_count": 0}}]);
    let archive = convert(ImportFormat::Github, &github.to_string());
    assert_eq!(comments_of(&archive, card(&archive, "Rest")).len(), 0);
    let linear = json!({"data": {"issues": {"nodes": [{"identifier": "ENG-9", "title": "Empty",
        "description": null, "dueDate": null, "parent": null, "assignee": null, "estimate": 2.5,
        "priority": 2.0, "labels": {"nodes": []}, "comments": {"nodes": []}, "state": {"name": "Todo"}}]},
        "pageInfo": {"hasNextPage": false}}});
    let archive = convert(ImportFormat::Linear, &linear.to_string());
    let priority = property(&archive, "Priority");
    let high = value(card(&archive, "Empty"), priority).expect("priority");
    assert_eq!(option_label(priority, high), "High");
    let asana = json!({"data": [{"gid": "1", "name": "Loose", "notes": "", "completed": null,
        "due_on": null, "start_on": null, "parent": null, "assignee": null, "memberships": [],
        "tags": [], "dependencies": [], "custom_fields": [{"name": "Priority", "enum_value": null,
        "display_value": null, "number_value": 3.5}]}], "next_page": null});
    let archive = convert(ImportFormat::Asana, &asana.to_string());
    assert_eq!(card(&archive, "Loose").title, "Loose");
}

#[test]
fn loops_of_parents_and_blocks_are_broken_and_depth_is_held() {
    let mut rows = String::from("Summary,Issue key,Status,Parent,Inward issue link (Blocks)\n");
    // A1 <- A2 <- A3 <- A4 <- A5 (parents), and A1 blocked by A2 blocked by A1.
    rows.push_str("One,A-1,To Do,A-5,A-2\nTwo,A-2,To Do,A-1,A-1\nThree,A-3,To Do,A-2,A-3\n");
    rows.push_str("Four,A-4,To Do,A-3,\nFive,A-5,To Do,A-4,\nSix,A-6,To Do,A-9,\n");
    let archive = convert(ImportFormat::Jira, &rows);
    let board = &archive.containers[0];
    let cards: Vec<&Block> = board
        .blocks
        .iter()
        .filter(|block| block.block_type == BlockType::Card)
        .collect();
    assert_eq!(cards.len(), 6);
    let depth_of = |block: &Block| {
        let mut depth = 1;
        let mut at = block.parent_id.clone();
        while let Some(parent) = cards.iter().find(|card| card.id == at) {
            depth += 1;
            assert!(depth <= 10, "parents go round");
            at = parent.parent_id.clone();
        }
        depth
    };
    for card in &cards {
        assert!(depth_of(card) <= usize::try_from(MAX_CARD_DEPTH).expect("depth"));
    }
    let relation = property(&archive, "Blocked by");
    let one = card(&archive, "One");
    let two = card(&archive, "Two");
    let three = card(&archive, "Three");
    let both = predecessors(one, relation).len() + predecessors(two, relation).len();
    assert_eq!(both, 1, "a loop of two blocks keeps one");
    assert!(
        predecessors(three, relation).is_empty(),
        "an issue blocks not itself"
    );
    assert_eq!(card(&archive, "Six").parent_id, "");
    assert!(
        archive
            .summary
            .warnings
            .iter()
            .any(|warning| warning.code == ImportWarningCode::ContentTruncated),
        "{:?}",
        archive.summary.warnings
    );
}

#[test]
fn exports_past_the_limits_or_of_other_shapes_are_refused() {
    let mut csv = String::from("Summary,Issue key\n");
    for at in 0..=10_000 {
        let _ = writeln!(csv, "Issue {at},K-{at}");
    }
    let error =
        convert_export(ImportFormat::Jira, csv.as_bytes(), &limits()).expect_err("too many");
    assert_eq!(error.kind(), ErrorKind::PayloadTooLarge, "{error}");
    for (format, text) in [
        (ImportFormat::Jira, "a,b\n1,2\n"),
        (
            ImportFormat::Linear,
            "{\"issues\": [{\"title\": \"no id\"}]}",
        ),
        (ImportFormat::Asana, "[1, 2"),
        (ImportFormat::Jira, "\u{0}"),
        (ImportFormat::Asana, "{\"data\": []}"),
    ] {
        let error = convert_export(format, text.as_bytes(), &limits()).expect_err(text);
        assert_eq!(error.kind(), ErrorKind::BadRequest, "{text}: {error}");
    }
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let error = convert_export(ImportFormat::Linear, deep.as_bytes(), &limits()).expect_err("deep");
    assert_eq!(error.kind(), ErrorKind::BadRequest, "{error}");
}

#[test]
fn the_new_formats_round_trip_their_names() {
    for (wire, format) in [
        ("confluence", ImportFormat::Confluence),
        ("jira", ImportFormat::Jira),
        ("linear", ImportFormat::Linear),
        ("github", ImportFormat::Github),
        ("asana", ImportFormat::Asana),
    ] {
        assert_eq!(wire.parse::<ImportFormat>().ok(), Some(format), "{wire}");
        assert_eq!(format.to_string(), wire, "{wire}");
    }
}

#[test]
fn text_nested_deeper_than_a_body_takes_is_kept_as_plain_text() {
    let body = format!("{}deep words", "> ".repeat(80));
    let issues = json!([{"number": 7, "title": "Deep", "body": body, "state": "OPEN",
        "comments": [{"author": {"login": "octo"}, "body": body}]}]);
    let archive = convert(ImportFormat::Github, &issues.to_string());
    let deep = card(&archive, "Deep");
    assert!(
        body_text(deep).contains("deep words"),
        "{}",
        body_text(deep)
    );
    let comments = comments_of(&archive, deep);
    assert!(body_text(comments[0]).contains("deep words"));
    let degraded = archive
        .summary
        .warnings
        .iter()
        .filter(|warning| warning.code == ImportWarningCode::MarkdownDegraded)
        .count();
    assert_eq!(degraded, 2, "{:?}", archive.summary.warnings);
}

#[test]
fn markup_and_days_read_as_written() {
    assert_eq!(
        jira_to_markdown(
            "h1. Title\n* one\n** two\n{noformat}a `b`{noformat}\n[site|https://x.y] [bad|javascript:x] {{mono}}",
            limits().deadline
        ),
        "# Title\n- one\n    - two\n\n```\na `b`\n```\n\n[site](<https://x.y>) bad ` mono `"
    );
    let adf = json!({"type": "doc", "content": [
        {"type": "bulletList", "content": [{"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "a*b"}]}]}]},
        {"type": "taskList", "content": [{"type": "taskItem", "attrs": {"state": "DONE"}, "content": [{"type": "text", "text": "done"}]}]}
    ]});
    let adf: RichText = serde_json::from_str(&adf.to_string()).expect("an ADF document");
    assert_eq!(
        adf.to_markdown(limits().deadline).expect("converted"),
        "- a\\*b\n\n- [x] done"
    );
    assert_eq!(
        parse_day("2024-06-03T23:30:00-05:00").as_deref(),
        Some("2024-06-04")
    );
    assert_eq!(parse_day("3/Jun/24").as_deref(), Some("2024-06-03"));
    assert_eq!(parse_day("June"), None);
    assert_eq!(
        parse_millis("2024-01-01T00:00:00Z"),
        Some(1_704_067_200_000)
    );
}

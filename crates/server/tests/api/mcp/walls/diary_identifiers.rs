//! No tool finds a diary by an identifier: every tool the server lists is asked by each it takes.
//! `asked_with_others` holds tools that take several, asked by one at a time beside others of what
//! the token reaches; of the rest, the 404 of the parent, a diary too, may answer for the child.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::api_tokens_diaries::{Space, WORD, a_space_with_a_diary, agent_of_the_space};
use crate::common::UNKNOWN_ID;
use crate::diaries::last_of;
use crate::files::{UNKNOWN_FILE, upload_in, uploaded_id};
use crate::mcp::records::in_workspace;
use crate::mcp::{called, refused, request, send};
use crate::personal_export_kinds::{id_of, made};

/// What is asked of the server here says of a diary, besides its identifiers.
const TOLD: [&str; 2] = ["moon.png", "봤다"];

/// A tool as the server lists it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToolEntry {
    name: String,
    input_schema: InputSchema,
}

#[derive(Deserialize)]
struct InputSchema {
    /// None of a tool that takes no argument.
    #[serde(default)]
    properties: BTreeMap<String, Property>,
    #[serde(default)]
    required: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Property {
    #[serde(default, rename = "type")]
    kind: Option<Kind>,
    /// The words it is one of.
    #[serde(default, rename = "enum")]
    words: Vec<String>,
    /// The shapes of one that may be left out, its own first.
    #[serde(default)]
    one_of: Vec<Property>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Kind {
    One(String),
    /// Of one that may be left out, with `null` last.
    Among(Vec<String>),
}

impl Property {
    fn word(&self) -> Option<&str> {
        let own = self.one_of.first().unwrap_or(self);
        own.words.first().map(String::as_str)
    }

    fn kind(&self) -> Option<&str> {
        match self.kind.as_ref()? {
            Kind::One(kind) => Some(kind),
            Kind::Among(kinds) => kinds.first().map(String::as_str),
        }
    }
}

/// The diary, its entry and its file, by their identifiers.
struct Diary<'a> {
    id: &'a str,
    entry: &'a str,
    file: &'a str,
}

impl<'a> Diary<'a> {
    fn of(space: &'a Space) -> Self {
        Self {
            id: &space.diary_id,
            entry: last_of(&space.entry),
            file: &space.file_id,
        }
    }

    /// What of the diary the argument `name` takes, if it identifies one thing.
    fn named(&self, name: &str) -> Option<&'a str> {
        match name {
            "fileId" => Some(self.file),
            "boardId" | "bookingLinkId" | "collectionId" | "containerId" | "courseId"
            | "deckContainerId" | "journalId" | "sourceContainerId" | "tripId" | "wikiId" => {
                Some(self.id)
            }
            _ => (name == "id" || name.ends_with("Id")).then_some(self.entry),
        }
    }

    #[track_caller]
    fn check_untold(&self, tool: &str, arguments: &Value, told: &str) {
        for secret in [self.id, self.entry, self.file].into_iter().chain(TOLD) {
            assert!(!told.contains(secret), "{tool} {arguments}: {told}");
        }
    }
}

/// The calls of `tool` about `diary` in the workspace `own`: with what it requires, then with
/// each identifier it may take, then with all.
fn calls_about(tool: &ToolEntry, own: &str, diary: &Diary<'_>) -> Vec<Value> {
    let InputSchema {
        properties,
        required,
    } = &tool.input_schema;
    let value = |name: &str| {
        let property = &properties[name];
        if let Some(word) = property.word() {
            return json!(word);
        }
        match (name, property.kind()) {
            ("workspaceId", _) => json!(own),
            ("cardIds", _) => json!([diary.entry]),
            ("cardKind", _) => json!("qa"),
            ("date" | "from" | "to", Some("string")) => json!("2024-02-29"),
            ("format", _) => json!("bibtex"),
            ("sourceKind", _) => json!("wiki"),
            ("to", _) => json!(2),
            (_, Some("integer")) => json!(1),
            (_, Some("boolean")) => json!(false),
            (_, Some("array")) => json!([WORD]),
            _ => json!(diary.named(name).unwrap_or(WORD)),
        }
    };
    // What a write says beside: the schema does not tell which of them it needs.
    let said = [
        "back",
        "endedAt",
        "kind",
        "sourceKind",
        "startedAt",
        "title",
    ];
    let base: Map<String, Value> = said
        .into_iter()
        .filter(|name| properties.contains_key(*name))
        .chain(required.iter().map(String::as_str))
        .map(|name| (name.to_owned(), value(name)))
        .collect();
    let optional: Map<String, Value> = properties
        .keys()
        .filter(|name| diary.named(name).is_some() && !base.contains_key(*name))
        .map(|name| (name.clone(), value(name)))
        .collect();
    let with =
        |more: Map<String, Value>| Value::Object(base.clone().into_iter().chain(more).collect());
    let each = optional
        .iter()
        .map(|(name, id)| with(Map::from_iter([(name.clone(), id.clone())])));
    let mut calls: Vec<Value> = std::iter::once(with(Map::new())).chain(each).collect();
    if optional.len() > 1 {
        calls.push(with(optional));
    }
    calls
}

/// Every tool the server lists, one added later too, finds nothing of the diary, or answers
/// without a word of it.
#[tokio::test]
async fn no_listed_tool_reads_or_writes_a_diary_named_in_any_argument() {
    let space = a_space_with_a_diary().await;
    let client = &space.th.client;
    let diary = Diary::of(&space);
    // More calls than one token may make in a minute.
    let agents = [&space.agent, &agent_of_the_space(&space.th).await];
    let days = format!("{}/days?from=2024-01-01&to=2024-12-31", space.diary);
    let days_before: Value = client.get(&days).await.ok_json();
    let entry_before: Value = client.get(&space.entry).await.ok_json();
    let listed: Value = send(agents[0], &request("tools/list", &json!({})))
        .await
        .ok_json();
    let tools: Vec<ToolEntry> =
        serde_json::from_value(listed["result"]["tools"].clone()).expect("tools with schemas");
    let (mut asked, mut unasked) = (agents.iter().cycle(), Vec::new());
    for tool in &tools {
        let name = &tool.name;
        let (mut names_it, mut let_in) = (false, false);
        for arguments in calls_about(tool, &space.own, &diary) {
            let said = arguments.to_string();
            let names = [diary.id, diary.entry, diary.file]
                .iter()
                .any(|id| said.contains(id));
            names_it |= names;
            let params = json!({"name": name, "arguments": arguments});
            let agent = asked.next().expect("an agent");
            let told: Value = send(agent, &request("tools/call", &params)).await.ok_json();
            // A call refused for its shape has not come to the diary.
            let Some(text) = told["result"]["content"][0]["text"].as_str() else {
                continue;
            };
            let answer: Value = serde_json::from_str(text).expect("the text is JSON");
            let refused = told["result"]["isError"] == true;
            let_in |= names && (!refused || answer["status"] == 404);
            diary.check_untold(name, &arguments, text);
        }
        if names_it && !let_in {
            unasked.push(name);
        }
    }
    assert!(
        unasked.is_empty(),
        "every call was refused for its shape: {unasked:?}"
    );
    let days_after: Value = client.get(&days).await.ok_json();
    assert_eq!(days_after, days_before, "no tool wrote to the diary");
    let entry_after: Value = client.get(&space.entry).await.ok_json();
    assert_eq!(entry_after, entry_before, "nor to its entry");
    space.th.teardown().await;
}

/// The tools that take several identifiers, asked with what is there in the space `ws`: a
/// board with a card and a file, a wiki with a page, a course with a unit and a journal with an
/// entry; and which of the identifiers, alone or together, name the diary instead.
async fn asked_with_others(space: &Space) -> Vec<(&'static str, Value, Vec<Vec<&'static str>>)> {
    let (client, ws, board) = (&space.th.client, &space.ws, &space.board_id);
    let plain = json!({"title": "plain", "visibility": "private"});
    let mut made_in = Vec::new();
    for (holder, held) in [
        ("wikis", "pages"),
        ("courses", "units"),
        ("journals", "entries"),
    ] {
        let holder = format!("{ws}/{holder}");
        let id = id_of(&made(client, &holder, &plain).await);
        let one = json!({"title": "plain"});
        let one = made(client, &format!("{holder}/{id}/{held}"), &one).await;
        made_in.push((id, id_of(&one)));
    }
    let [(wiki, page), (course, unit), (journal, entry)] = &made_in[..] else {
        unreachable!("three were made");
    };
    let card = json!({"title": "plain"});
    let card = id_of(&made(client, &format!("{ws}/boards/{board}/cards"), &card).await);
    let file = uploaded_id(&upload_in(client, &space.own, board, "plain.txt", b"plain").await);

    let each = |names: &[&'static str]| names.iter().map(|name| vec![*name]).collect::<Vec<_>>();
    let on_card = json!({"kind": "card", "containerId": board, "itemId": card});
    let mut said_on_card = on_card.clone();
    said_on_card["markdown"] = json!("plain");
    let from = |kind: &str, holder: &str, target: &str| {
        json!({"cardKind": "qa", "front": "?", "back": "!", "sourceKind": kind,
               "sourceContainerId": holder, "sourceTargetId": target})
    };
    let mut in_deck = from("wiki", wiki, page);
    in_deck["deckContainerId"] = json!(board);
    let mut of_source = each(&["sourceContainerId", "sourceTargetId"]);
    of_source.push(vec!["sourceContainerId", "sourceTargetId"]);
    let mut of_deck = of_source.clone();
    of_deck.push(vec!["deckContainerId"]);
    vec![
        (
            "get_item",
            json!({"kind": "card", "containerId": board, "id": card}),
            each(&["containerId", "id"]),
        ),
        ("list_comments", on_card, each(&["containerId", "itemId"])),
        (
            "post_comment",
            said_on_card,
            each(&["containerId", "itemId"]),
        ),
        (
            "get_file_text",
            json!({"containerId": board, "fileId": file}),
            each(&["containerId", "fileId"]),
        ),
        (
            "save_card",
            json!({"boardId": board, "parentId": card, "title": "under"}),
            each(&["boardId", "parentId"]),
        ),
        (
            "list_page_revisions",
            json!({"wikiId": wiki, "pageId": page}),
            each(&["wikiId", "pageId"]),
        ),
        (
            "save_page_or_unit",
            json!({"kind": "page", "containerId": wiki, "parentId": page, "title": "under"}),
            each(&["containerId", "parentId"]),
        ),
        (
            "get_study_unit_links",
            json!({"courseId": course, "unitId": unit}),
            each(&["courseId", "unitId"]),
        ),
        (
            "save_time_entry",
            json!({"kind": "study", "startedAt": 1, "endedAt": 2,
                   "containerId": course, "blockId": unit}),
            each(&["containerId", "blockId"]),
        ),
        (
            "update_journal_entry",
            json!({"journalId": journal, "entryId": entry, "title": "anew"}),
            each(&["journalId", "entryId"]),
        ),
        ("create_review_card", in_deck, of_deck),
        (
            "create_review_card",
            from("wiki", wiki, page),
            of_source.clone(),
        ),
        ("create_review_card", from("file", board, &file), of_source),
        (
            "create_review_card",
            from("paper", board, page),
            each(&["sourceContainerId"]),
        ),
    ]
}

/// A tool does what it is asked with identifiers of what the token reaches, and nothing with
/// one of the diary among them: no check of one identifier stands in for that of another. The
/// refusal is that of an identifier of nothing, so it does not tell that the diary is there.
#[tokio::test]
async fn each_identifier_of_a_tool_is_kept_from_the_diary_by_itself() {
    let space = a_space_with_a_diary().await;
    let diary = Diary::of(&space);
    for (tool, arguments, swaps) in asked_with_others(&space).await {
        let arguments = in_workspace(&space.own, &arguments);
        called(&space.agent, tool, &arguments).await;
        for names in swaps {
            let (mut asked, mut of_nothing) = (arguments.clone(), arguments.clone());
            for name in names {
                let is_file = name == "fileId"
                    || (name == "sourceTargetId" && arguments["sourceKind"] == "file");
                let (of_diary, unknown) = if is_file {
                    (Some(diary.file), UNKNOWN_FILE)
                } else {
                    (diary.named(name), UNKNOWN_ID)
                };
                asked[name] = json!(of_diary.expect("an identifier"));
                of_nothing[name] = json!(unknown);
            }
            let problem = refused(&space.agent, tool, &asked).await;
            // What a card or page is under is one of its own board or wiki, or the request is bad.
            let status = if asked["parentId"] == diary.entry {
                400
            } else {
                404
            };
            assert_eq!(problem["status"], status, "{tool} {asked}: {problem}");
            diary.check_untold(tool, &asked, &problem.to_string());
            let nothing = refused(&space.agent, tool, &of_nothing).await;
            assert_eq!(problem, nothing, "{tool} {asked}");
        }
    }
    space.th.teardown().await;
}

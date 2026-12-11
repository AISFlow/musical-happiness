//! PG18 API tests of the exports of other apps the hub registers (`29T`, `29R`, `29S`):
//! the hub tells a calendar, an Evernote notebook, a Confluence space, a Keep Takeout,
//! a Logseq graph and a Bear backup apart by themselves, and reads a tracker's or a task
//! manager's file, Apple Notes and Roam as the member names them; each dry run stores
//! nothing and agrees with its commit, through the import route's own converters. Day
//! One goes into a diary of the member's own space only, and the hub refuses it as the
//! route does.

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::common::{ApiResponse, Client, Setup, TEST_WS, TestServer};
use crate::migrations_academic::{commit, count_rows, upload, zip_of};

/// One export: its file, its bytes, the format it is, and whether the member must name
/// it (a file that looks like a spreadsheet, a Trello board or a vault).
struct Export {
    file: &'static str,
    bytes: Vec<u8>,
    format: &'static str,
    named: bool,
}

const ICS: &str = concat!(
    "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Product Calendar\r\n",
    "BEGIN:VEVENT\r\nUID:standup-001@fvoci.test\r\nSUMMARY:Morning Standup\r\n",
    "DTSTART;TZID=Asia/Seoul:20260504T093000\r\nDTEND;TZID=Asia/Seoul:20260504T100000\r\n",
    "END:VEVENT\r\nEND:VCALENDAR\r\n",
);

const TODOIST_CSV: &str = concat!(
    "TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n",
    "section,Doing,,,,,,,,\n",
    "task,Launch v1,Ship migration pack,1,1,alice,,2026-05-20,en,Asia/Seoul\n",
);

const JIRA_CSV: &str = concat!(
    "Summary,Issue key,Issue id,Issue Type,Status,Priority,Project name\n",
    "Portal epic,DEV-100,1,Epic,To Do,High,Developer Portal\n",
    "Build API,DEV-108,2,Story,In Progress,Medium,Developer Portal\n",
);

const ENTITIES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<hibernate-generic datetime="2024-06-01 10:00:00">
<object class="Space" package="com.atlassian.confluence.spaces"><id name="id">7</id><property name="name"><![CDATA[Engineering]]></property></object>
<object class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id><property name="title"><![CDATA[Home]]></property><property name="position">0</property><property name="contentStatus"><![CDATA[current]]></property></object>
<object class="BodyContent" package="com.atlassian.confluence.core"><id name="id">100</id><property name="body"><![CDATA[<p>Start here.</p>]]></property><property name="content" class="Page" package="com.atlassian.confluence.pages"><id name="id">10</id></property><property name="bodyType">2</property></object>
</hibernate-generic>"#;

const ENEX: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
    "<!DOCTYPE en-export SYSTEM \"http://xml.evernote.com/pub/evernote-export4.dtd\">\n",
    "<en-export export-date=\"20240101T000000Z\" application=\"Evernote\" version=\"10.0\">\n",
    "<note><title>Groceries</title><content><![CDATA[<en-note><p>milk</p></en-note>]]></content>",
    "<created>20230102T030405Z</created></note>\n</en-export>\n",
);

fn exports() -> Vec<Export> {
    let keep = json!({"title": "Groceries", "textContent": "apples", "isTrashed": false,
        "userEditedTimestampUsec": 1_684_100_000_000_000_i64});
    let github = json!([{"number": 412, "title": "Crash", "state": "OPEN"}]);
    let roam =
        json!([{"title": "Topic", "children": [{"string": "Overview", "uid": "aaaaaaaaa"}]}]);
    let export = |file, bytes: Vec<u8>, format, named| Export {
        file,
        bytes,
        format,
        named,
    };
    vec![
        export("calendar.ics", ICS.as_bytes().to_vec(), "ics", false),
        export("notes.enex", ENEX.as_bytes().to_vec(), "evernote", false),
        export(
            "space.zip",
            zip_of(&[("entities.xml", ENTITIES.as_bytes())]),
            "confluence",
            false,
        ),
        export(
            "takeout.zip",
            zip_of(&[("Takeout/Keep/Groceries.json", keep.to_string().as_bytes())]),
            "keep",
            false,
        ),
        export(
            "graph.zip",
            zip_of(&[
                ("my-graph/pages/Project.md", b"- The project".as_slice()),
                ("my-graph/logseq/config.edn", b"{:meta/version 1}"),
            ]),
            "logseq",
            false,
        ),
        export(
            "backup.bear2bk",
            zip_of(&[("Bear/Plan.textbundle/text.md", b"# Plan\n- one".as_slice())]),
            "bear",
            false,
        ),
        export(
            "todoist.csv",
            TODOIST_CSV.as_bytes().to_vec(),
            "todoist",
            true,
        ),
        export("jira.csv", JIRA_CSV.as_bytes().to_vec(), "jira", true),
        export(
            "issues.json",
            github.to_string().into_bytes(),
            "github",
            true,
        ),
        export(
            "apple.zip",
            zip_of(&[("Notes/Home/List.md", b"# List\n- [ ] milk".as_slice())]),
            "apple_notes",
            true,
        ),
        export("roam.json", roam.to_string().into_bytes(), "roam", true),
    ]
}

async fn inspect_as(client: &Client, upload_id: &str, format: Option<&str>) -> ApiResponse {
    let mut body = json!({ "uploadId": upload_id });
    if let Some(format) = format {
        body["format"] = json!(format);
    }
    client
        .post(&format!("{TEST_WS}/migrations/inspect"), &body)
        .await
}

/// The rows of the tables an export fills.
async fn rows(ts: &TestServer) -> Vec<i64> {
    let mut rows = Vec::new();
    for table in ["containers", "blocks", "files"] {
        rows.push(count_rows(ts, table).await);
    }
    rows
}

#[tokio::test]
async fn each_export_dry_run_stores_nothing_and_agrees_with_its_commit() {
    let ts = Setup::native().start().await.init_basic().await;
    for Export {
        file,
        bytes,
        format,
        named,
    } in exports()
    {
        let upload_id = upload(&ts.client, file, &bytes).await;
        let unnamed = inspect_as(&ts.client, &upload_id, None).await;
        if named {
            // Without its name the file is read as what it looks like, or not at all.
            let read_as = (unnamed.status == StatusCode::OK).then(|| unnamed.value());
            assert!(
                read_as
                    .as_ref()
                    .is_none_or(|read| read["detectedFormat"] != format),
                "{file}: {read_as:?}"
            );
        } else {
            unnamed.check_ok();
            assert_eq!(unnamed.value()["detectedFormat"], format, "{file}");
        }
        let before = rows(&ts).await;
        let inspected = inspect_as(&ts.client, &upload_id, Some(format)).await;
        inspected.check_ok();
        let inspected = inspected.value();
        assert_eq!(inspected["detectedFormat"], format, "{file}: {inspected}");
        assert!(
            inspected["estimatedItems"].as_u64() > Some(0),
            "{file}: {inspected}"
        );
        assert_eq!(rows(&ts).await, before, "{file}: a dry run stores nothing");

        let mut body = json!({ "uploadId": upload_id });
        if named {
            body["format"] = json!(format);
        }
        let committed = commit(&ts.client, &body).await;
        committed.check_ok();
        let committed: Value = committed.value();
        assert_eq!(
            committed["summary"]["format"], format,
            "{file}: {committed}"
        );
        assert_eq!(committed["detectedFormat"], format, "{file}");
        assert_eq!(
            committed["conceptBridgeKey"], inspected["conceptBridgeKey"],
            "{file}"
        );
        let created = committed["createdContainers"].as_array().map(Vec::len);
        assert!(created > Some(0), "{file}: {committed}");
        assert!(
            rows(&ts).await[0] > before[0],
            "{file}: the commit stores it"
        );
    }
    ts.teardown().await;
}

#[tokio::test]
async fn day_one_and_a_file_named_as_another_format_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let journal = zip_of(&[("Journal.json", br#"{"entries": []}"#.as_slice())]);
    let upload_id = upload(&ts.client, "journal.zip", &journal).await;
    let before = rows(&ts).await;
    inspect_as(&ts.client, &upload_id, Some("dayone"))
        .await
        .check_status(StatusCode::FORBIDDEN);
    commit(
        &ts.client,
        &json!({ "uploadId": upload_id, "format": "dayone" }),
    )
    .await
    .check_status(StatusCode::FORBIDDEN);
    assert_eq!(rows(&ts).await, before, "Day One stores nothing here");

    // A calendar named an Anki deck is read as what it is, and refused.
    let upload_id = upload(&ts.client, "calendar.ics", ICS.as_bytes()).await;
    let refused = inspect_as(&ts.client, &upload_id, Some("anki")).await;
    refused.check_status(StatusCode::BAD_REQUEST);
    assert!(refused.text().contains("not as anki"), "{}", refused.text());
    // A calendar named a Jira export is held to Jira's extensions.
    inspect_as(&ts.client, &upload_id, Some("jira"))
        .await
        .check_status(StatusCode::BAD_REQUEST);
    ts.teardown().await;
}

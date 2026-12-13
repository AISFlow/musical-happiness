//! PG18 API integration tests for Wave 29T personal migrations:
//! `.ics` Calendar (`TZID`, `VALUE=DATE`, `RRULE`, `UID` dedup), `Todoist` / `TickTick` /
//! `MS To Do` -> Kanban `Board`, and `Day One` (`.zip` + `photos/`) -> personal `Diary`.

use std::io::{Cursor, Write as _};

use fvoci_model::{
    Block, CONTAINER_TITLE_MAX_CHARS, Card, Container, DiaryEntry, OrgKind, UserWorkspace,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;

use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID};
use crate::fake_oidc::{FakeProvider, Person};
use crate::first_password::FIRST_PASSWORD;
use crate::oidc::{Browser, org_of, server_for, set_provider};
use crate::own_space::workspaces_and_own;

const TINY_PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\nIDATx\x9cc\x00\x01\x00\x00\x05\x00\x01\r\n-\xb4\x00\x00\x00\x00IEND\xaeB`\x82";

async fn import_board(
    client: &Client,
    ws_id: &str,
    name: &str,
    bytes: &[u8],
    format: &str,
    board_id: Option<&str>,
) -> Value {
    let uid = crate::uploads::tus_upload_import(client, ws_id, name, bytes)
        .await
        .expect("tus import upload");
    let body = match board_id {
        Some(bid) => json!({"uploadId": uid, "format": format, "boardId": bid}),
        None => json!({"uploadId": uid, "format": format}),
    };
    let res = client
        .post(&format!("/w/{ws_id}/archive/import"), &body)
        .await;
    res.check_ok();
    res.value()
}

async fn import_dayone(client: &Client, ws_id: &str, diary_id: &str, bytes: &[u8]) -> ApiResponse {
    let uid = crate::uploads::tus_upload_import(client, ws_id, "dayone.zip", bytes)
        .await
        .expect("tus dayone upload");
    client
        .post(
            &format!("/w/{ws_id}/diaries/import"),
            &json!({"diaryId": diary_id, "uploadId": uid}),
        )
        .await
}

async fn list_cards(client: &Client, ws_id: &str, board_id: &str) -> Vec<Card> {
    client
        .get(&format!("/w/{ws_id}/boards/{board_id}/cards?perPage=50"))
        .await
        .ok_json()
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer.start_file(*name, opts).expect("start entry");
        writer.write_all(data).expect("write entry");
    }
    writer.finish().expect("finish zip").into_inner()
}

async fn personal_workspace(client: &Client) -> UserWorkspace {
    let listed: Vec<UserWorkspace> = client.get("/users/me/workspaces").await.ok_json();
    listed
        .into_iter()
        .find(|w| w.kind == OrgKind::Personal)
        .expect("personal workspace")
}

async fn ensure_diary(client: &Client, ws_id: &str) -> Container {
    client
        .post(&format!("/w/{ws_id}/diaries"), &json!({"ifNone": true}))
        .await
        .created_json()
}

#[tokio::test]
async fn ics_import_creates_calendar_board_and_deduplicates_uid_on_reimport() {
    let ts = Setup::native().start().await.init_basic().await;
    let first_ics = concat!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Product Calendar\r\n",
        "BEGIN:VEVENT\r\nUID:standup-001@fvoci.test\r\nSUMMARY:Morning Standup\r\n",
        "DTSTART;TZID=Asia/Seoul:20260504T093000\r\nDTEND;TZID=Asia/Seoul:20260504T100000\r\n",
        "DESCRIPTION:Daily sync\\nBring blockers\r\nLOCATION:Room 4B\\, Seoul\r\n",
        "RRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,WE,FR;UNTIL=20261231\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:offsite-002@fvoci.test\r\nSUMMARY:Team Offsite\r\n",
        "DTSTART;VALUE=DATE:20260510\r\nDTEND;VALUE=DATE:20260513\r\nEND:VEVENT\r\n",
        "END:VCALENDAR\r\n",
    );

    let summary = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "product.ics",
        first_ics.as_bytes(),
        "ics",
        None,
    )
    .await;
    assert_eq!(summary["format"], json!("ics"));
    assert_eq!(summary["imported"]["boards"], json!(1));
    assert_eq!(summary["imported"]["cards"], json!(2));
    let board_id = summary["containerIds"][0].as_str().expect("board id");

    let board: Container = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/containers/{board_id}"))
        .await
        .ok_json();
    assert_eq!(board.title, "Product Calendar");
    assert!(board.due_date_property_id.is_some());
    assert!(board.done_when.is_some());

    let views: Vec<Block> = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/boards/{board_id}/views"))
        .await
        .ok_json();
    assert_eq!(views[0].fields.get("viewType"), Some(&json!("calendar")));

    let cards = list_cards(&ts.client, TEST_WORKSPACE_ID, board_id).await;
    assert_eq!(cards.len(), 2);
    let standup = cards
        .iter()
        .find(|c| c.title == "Morning Standup")
        .expect("standup");
    assert!(standup.recurrence.is_some());
    let offsite = cards
        .iter()
        .find(|c| c.title == "Team Offsite")
        .expect("offsite");
    let due_id = board.due_date_property_id.as_deref().expect("due prop");
    assert_eq!(
        offsite.properties[due_id],
        json!({"from": "2026-05-10", "to": "2026-05-12"}),
    );

    // Re-import into existing board: standup-001 skipped, retro-003 created.
    let second_ics = concat!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n",
        "BEGIN:VEVENT\r\nUID:standup-001@fvoci.test\r\nSUMMARY:Morning Standup\r\n",
        "DTSTART;TZID=Asia/Seoul:20260504T093000\r\nEND:VEVENT\r\n",
        "BEGIN:VEVENT\r\nUID:retro-003@fvoci.test\r\nSUMMARY:Sprint Retro\r\n",
        "DTSTART:20260515T070000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let re_sum = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "product-update.ics",
        second_ics.as_bytes(),
        "ics",
        Some(board_id),
    )
    .await;
    assert_eq!(re_sum["imported"]["cards"], json!(1));
    assert_eq!(re_sum["skipped"][0]["code"], json!("duplicate_skipped"));
    assert_eq!(
        list_cards(&ts.client, TEST_WORKSPACE_ID, board_id)
            .await
            .len(),
        3
    );
}

#[tokio::test]
async fn task_imports_map_todoist_ticktick_and_ms_todo_to_kanban_boards() {
    let ts = Setup::native().start().await.init_basic().await;

    let todoist_csv = concat!(
        "TYPE,CONTENT,DESCRIPTION,PRIORITY,INDENT,AUTHOR,RESPONSIBLE,DATE,DATE_LANG,TIMEZONE\n",
        "section,Doing,,,,,,,,\n",
        "task,Launch v1,Ship migration pack,1,1,alice,,2026-05-20 every! 1 week,en,Asia/Seoul\n",
        "note,Double-check ports,,,,alice,,,,\n",
        "task,Write release checklist,Subtask body,2,2,alice,,2026-05-19,en,Asia/Seoul\n",
    );
    let todoist_sum = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "todoist.csv",
        todoist_csv.as_bytes(),
        "todoist",
        None,
    )
    .await;
    assert_eq!(todoist_sum["imported"]["cards"], json!(2));
    assert_eq!(todoist_sum["imported"]["comments"], json!(1));
    let todoist_board_id = todoist_sum["containerIds"][0]
        .as_str()
        .expect("todoist board");
    let todoist_cards = list_cards(&ts.client, TEST_WORKSPACE_ID, todoist_board_id).await;
    let parent = todoist_cards
        .iter()
        .find(|c| c.title == "Launch v1")
        .expect("parent");
    let sub = todoist_cards
        .iter()
        .find(|c| c.title == "Write release checklist")
        .expect("sub");
    assert_eq!(sub.parent_id, parent.id);
    assert!(parent.recurrence.is_some());

    let ticktick_csv = concat!(
        "\"Date: 2026-05-01+0900\"\n\"Version: 7.1\"\n",
        "\"Folder Name\",\"List Name\",\"Title\",\"Kind\",\"Tags\",\"Content\",\"Is All Day\",\"Start Date\",\"Due Date\",\"Reminder\",\"Repeat\",\"Priority\",\"Status\",\"Timezone\",\"Column Name\",\"taskId\",\"parentId\"\n",
        "\"Work\",\"Backend\",\"Audit SQL\",\"TEXT\",\"db\",\"▫ Verify RLS\",\"true\",\"\",\"2026-05-22T00:00:00+0900\",\"\",\"RRULE:FREQ=DAILY;INTERVAL=2\",\"5\",\"0\",\"Asia/Seoul\",\"Review\",\"t1\",\"\"\n",
    );
    let ticktick_sum = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "ticktick.csv",
        ticktick_csv.as_bytes(),
        "ticktick",
        None,
    )
    .await;
    assert_eq!(ticktick_sum["imported"]["cards"], json!(1));

    let ms_json = br#"{"lists":[{"displayName":"Operations","tasks":[{"id":"m-1","title":"Rotate staging keys","importance":"high","status":"notStarted","dueDateTime":{"dateTime":"2026-06-01T00:00:00","timeZone":"UTC"},"recurrence":{"pattern":{"type":"weekly","interval":1,"daysOfWeek":["monday"]}},"checklistItems":[{"id":"s-1","displayName":"Notify on-call","isChecked":false}]}]}]}"#;
    let ms_sum = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "mstodo.json",
        ms_json,
        "mstodo",
        None,
    )
    .await;
    assert_eq!(ms_sum["imported"]["cards"], json!(2));
}

#[tokio::test]
async fn dayone_import_refuses_shared_orgs_other_users_and_non_diaries() {
    let ts = Setup::native().start().await.init_basic().await;
    let bob = ts.add_user("bob-dayone").await;
    let alice_own = personal_workspace(&ts.client).await;
    let diary = ensure_diary(&ts.client, &alice_own.id).await;
    let payload = json!({"diaryId": diary.id, "uploadId": fvoci_model::new_id()});

    let shared = ts
        .client
        .post(&format!("/w/{TEST_WORKSPACE_ID}/diaries/import"), &payload)
        .await;
    assert_eq!(shared.status, StatusCode::NOT_FOUND);

    let archive = ts
        .client
        .post(
            &format!("/w/{}/archive/import", alice_own.id),
            &json!({"uploadId": fvoci_model::new_id(), "format": "dayone"}),
        )
        .await;
    assert_eq!(archive.status, StatusCode::FORBIDDEN);

    let other_user = bob
        .post(&format!("/w/{}/diaries/import", alice_own.id), &payload)
        .await;
    assert_eq!(other_user.status, StatusCode::NOT_FOUND);

    let own_board: Container = ts
        .client
        .post(
            &format!("/w/{}/boards", alice_own.id),
            &json!({"title": "Personal Board", "visibility": "private"}),
        )
        .await
        .created_json();
    let non_diary = ts
        .client
        .post(
            &format!("/w/{}/diaries/import", alice_own.id),
            &json!({"diaryId": own_board.id, "uploadId": fvoci_model::new_id()}),
        )
        .await;
    assert_eq!(non_diary.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn dayone_import_merges_same_day_entries_without_overwriting_and_dedups_photos() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice_own = personal_workspace(&ts.client).await;
    let diary = ensure_diary(&ts.client, &alice_own.id).await;

    let seeded: DiaryEntry = ts
        .client
        .post(
            &format!("/w/{}/diaries/{}/entries", alice_own.id, diary.id),
            &json!({"date": "2025-04-12", "weather": "Sunny"}),
        )
        .await
        .created_json();
    ts.client
        .patch(
            &format!("/w/{}/diaries/{}/entries/{}", alice_own.id, diary.id, seeded.id),
            &json!({
                "readAt": seeded.updated_at,
                "body": {"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "Handwritten note before import."}]}]}
            }),
        )
        .await
        .check_ok();

    let journal = json!({
        "entries": [
            {
                "uuid": "E-MORNING",
                "creationDate": "2025-04-11T23:30:00Z",
                "timeZone": "Asia/Seoul",
                "text": "Morning walk.\n\n![](dayone-moment://PIC_A)",
                "photos": [{"identifier": "PIC_A", "md5": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "type": "png", "orderInEntry": 0}]
            },
            {
                "uuid": "E-EVENING",
                "creationDate": "2025-04-12T12:45:00Z",
                "timeZone": "Asia/Seoul",
                "text": "Quiet evening tea.",
                "starred": true,
                "tags": ["tea", "spring"]
            },
            {
                "uuid": "E-NEXTDAY",
                "creationDate": "2025-04-13T03:00:00Z",
                "timeZone": "Asia/Seoul",
                "text": "Second day photo.",
                "photos": [{"identifier": "PIC_B", "md5": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "type": "png", "orderInEntry": 0}]
            }
        ]
    });
    let zip_bytes = build_zip(&[
        ("Journal.json", journal.to_string().as_bytes()),
        ("photos/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png", TINY_PNG),
        ("photos/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.png", TINY_PNG),
    ]);

    let imported = import_dayone(&ts.client, &alice_own.id, &diary.id, &zip_bytes).await;
    imported.check_ok();
    let sum = imported.value();
    assert_eq!(sum["format"], json!("dayone"));
    assert_eq!(sum["imported"]["entries"], json!(3));
    assert_eq!(sum["imported"]["files"], json!(2));

    let apr12: Vec<DiaryEntry> = ts
        .client
        .get(&format!(
            "/w/{}/diaries/{}/days/04-12",
            alice_own.id, diary.id
        ))
        .await
        .ok_json();
    assert_eq!(apr12.len(), 1);
    assert_eq!(apr12[0].weather, "Sunny");
    let body_text = apr12[0].body.as_ref().expect("merged body").text();
    assert!(body_text.contains("Handwritten note before import."));
    assert!(body_text.contains("08:30") && body_text.contains("Morning walk."));
    assert!(body_text.contains("21:45") && body_text.contains("Quiet evening tea."));
    assert!(body_text.contains("#tea"));

    let file_ids = apr12[0].body.as_ref().expect("body").file_ids();
    assert_eq!(file_ids.len(), 1);
    let fetched = ts
        .client
        .get(&format!(
            "/w/{}/containers/{}/files/{}",
            alice_own.id, diary.id, file_ids[0]
        ))
        .await;
    fetched.check_ok();
    assert_eq!(fetched.body, TINY_PNG);

    let system = ts.app.store().system();
    let sql = format!(
        "SELECT CAST(ref_count AS TEXT) FROM blobs WHERE org_id = '{}'",
        alice_own.org_id
    );
    let ref_counts = system.texts_unchecked(&sql).await.expect("query blobs");
    assert_eq!(ref_counts, vec!["2".to_owned()]);
}

#[tokio::test]
async fn dayone_import_enforces_password_step_up_for_oidc_session() {
    let fake = FakeProvider::start().await;
    let ts = server_for(&fake).await;
    let org_id = org_of(&ts).await;
    set_provider(&ts, &org_id, &fake).await;
    let browser = Browser::new(&ts, &fake);
    let mut ada = Person::new("subject-dayone-ada", "dayone-ada@example.com");
    ada.preferred_username = Some("dayoneada".to_owned());
    fake.sign_in_as(ada);

    let oidc_client = ts.client_with_token(browser.sign_in(&org_id).await.token());
    let (_, own) = workspaces_and_own(&oidc_client).await;
    let diary = ensure_diary(&oidc_client, &own.id).await;
    let set_pw = oidc_client
        .put("/users/me/password", &json!({"password": FIRST_PASSWORD}))
        .await;
    set_pw.check_no_content();
    let unconfirmed = ts.client_with_token(&set_pw.session_cookie().expect("unconfirmed cookie"));
    let step_up = unconfirmed
        .post(
            &format!("/w/{}/diaries/import", own.id),
            &json!({"diaryId": diary.id, "uploadId": fvoci_model::new_id()}),
        )
        .await;
    assert_eq!(step_up.status, StatusCode::UNAUTHORIZED);
    assert_eq!(step_up.error_reason(), "password_sign_in_required");

    let confirmed_res = unconfirmed
        .post(
            "/users/me/password/confirm",
            &json!({"password": FIRST_PASSWORD}),
        )
        .await;
    confirmed_res.check_no_content();
    let stepped_up = ts.client_with_token(&confirmed_res.session_cookie().expect("stepped cookie"));
    let zip_bytes = build_zip(&[(
        "Journal.json",
        br#"{"entries":[{"uuid":"S1","creationDate":"2025-05-01T08:00:00Z","timeZone":"UTC","text":"Stepped up."}]}"#,
    )]);
    let ok_res = import_dayone(&stepped_up, &own.id, &diary.id, &zip_bytes).await;
    ok_res.check_ok();
    assert_eq!(ok_res.value()["imported"]["entries"], json!(1));
}

#[tokio::test]
async fn ics_import_caps_300_char_calendar_title_to_container_limit() {
    let ts = Setup::native().start().await.init_basic().await;
    let long_title = "일".repeat(300);
    let ics = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:{long_title}\r\n\
         BEGIN:VEVENT\r\nUID:long-cal-1\r\nDTSTART:20260501T090000Z\r\nSUMMARY:Standup\r\n\
         END:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let summary = import_board(
        &ts.client,
        TEST_WORKSPACE_ID,
        "long-cal.ics",
        ics.as_bytes(),
        "ics",
        None,
    )
    .await;
    assert_eq!(summary["imported"]["boards"], json!(1));
    assert!(
        summary["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .any(|w| w["code"] == "content_truncated"),
        "{summary}"
    );
    let board_id = summary["containerIds"][0].as_str().expect("board id");
    let board: Container = ts
        .client
        .get(&format!("/w/{TEST_WORKSPACE_ID}/containers/{board_id}"))
        .await
        .ok_json();
    assert_eq!(board.title.chars().count(), CONTAINER_TITLE_MAX_CHARS);
    ts.teardown().await;
}

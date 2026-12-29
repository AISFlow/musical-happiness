//! Spreadsheets imported as the cards of a board: their preview, a new board of one, and
//! their rows added to a board that is there (`previewSpreadsheet`,
//! `importSpreadsheetBoard`, `importSpreadsheetCards`).

use fvoci_model::{
    Card, CardPropertyDefinition, Container, ContainerRole, ContainerVisibility, PropertyColor,
    PropertyOption, PropertyType, SpreadsheetBoardImported, SpreadsheetCardsImported,
    SpreadsheetPreview, new_id,
};
use fvoci_server::file_text::fixtures::{build_cfb_v3, build_zip};
use fvoci_server::file_text::xlsx_fixtures::{XlsxParts, XlsxSheet, build_xlsx, xlsx_styles};
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::board_broadcasts::WorkspaceSocket;
use crate::boards::{add_member, board_with_admin, member};
use crate::common::{
    ApiResponse, Client, HIDDEN_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer,
};

/// Where a spreadsheet is previewed, and where one makes a board.
const PREVIEW: &str = "/boards/preview-spreadsheet";
const IMPORT: &str = "/boards/import-spreadsheet";

/// Sends a form to `path` under the test workspace: the file and the text parts.
async fn send_form(
    client: &Client,
    path: &str,
    file_name: &str,
    bytes: Vec<u8>,
    texts: &[(&str, String)],
) -> ApiResponse {
    let mut form = Form::new().part("file", Part::bytes(bytes).file_name(file_name.to_owned()));
    for (name, text) in texts {
        form = form.text((*name).to_owned(), text.clone());
    }
    Client::send(
        client
            .request(Method::POST, &format!("{TEST_WS}{path}"))
            .timeout(std::time::Duration::from_secs(600))
            .multipart(form),
    )
    .await
}

async fn preview(client: &Client, file_name: &str, bytes: Vec<u8>) -> ApiResponse {
    send_form(client, PREVIEW, file_name, bytes, &[]).await
}

/// The text part that carries an import's options, where it has any.
fn options_part(options: Option<Value>) -> Vec<(&'static str, String)> {
    let part = options.map(|options| ("options", options.to_string()));
    part.into_iter().collect()
}

async fn import_board(
    client: &Client,
    file_name: &str,
    bytes: Vec<u8>,
    options: Option<Value>,
) -> ApiResponse {
    let texts = options_part(options);
    send_form(client, IMPORT, file_name, bytes, &texts).await
}

async fn import_cards(
    client: &Client,
    board_id: &str,
    file_name: &str,
    bytes: Vec<u8>,
    options: Option<Value>,
) -> ApiResponse {
    let texts = options_part(options);
    let path = format!("/boards/{board_id}/import-spreadsheet");
    send_form(client, &path, file_name, bytes, &texts).await
}

async fn cards_of(client: &Client, board_id: &str) -> Vec<Card> {
    let cards = format!("{TEST_WS}/boards/{board_id}/cards?perPage=200");
    client.get(&cards).await.json()
}

fn column_types(preview: &SpreadsheetPreview) -> Vec<(String, PropertyType)> {
    preview
        .inferred_columns
        .iter()
        .map(|column| {
            let target = serde_json::to_value(column.target).expect("a target");
            (
                target.as_str().unwrap_or_default().to_owned(),
                column.property_type,
            )
        })
        .collect()
}

fn named<'a>(board: &'a Container, name: &str) -> &'a CardPropertyDefinition {
    board
        .card_properties
        .iter()
        .find(|definition| definition.name == name)
        .unwrap_or_else(|| panic!("the board has the property {name}"))
}

#[tokio::test]
async fn csv_in_utf8_with_its_mark_and_in_cp949_and_tsv_make_boards() {
    let ts = Setup::native().start().await.init_basic().await;
    let text = "\u{feff}제목,상태,점수,마감,완료\n첫 카드,할 일,\"1,200\",2026-03-05,예\n\n\
                둘째,진행 중,3,2026.3.6,아니오\n셋째,할 일,4.5,2026/03/07,완료\n";
    let previewed = preview(&ts.client, "업무 목록.csv", text.into()).await;
    let previewed: SpreadsheetPreview = previewed.json();
    assert_eq!(previewed.headers, ["제목", "상태", "점수", "마감", "완료"]);
    assert_eq!(previewed.total_rows, 3);
    assert_eq!(previewed.sheets, ["업무 목록"]);
    assert_eq!(previewed.sample_rows[0][2], "1,200");
    assert_eq!(
        column_types(&previewed),
        [
            ("title".to_owned(), PropertyType::Text),
            ("newProperty".to_owned(), PropertyType::Select),
            ("newProperty".to_owned(), PropertyType::Number),
            ("newProperty".to_owned(), PropertyType::Date),
            ("newProperty".to_owned(), PropertyType::Checkbox),
        ]
    );

    let made = import_board(&ts.client, "업무 목록.csv", text.into(), None).await;
    made.check_created();
    let made: SpreadsheetBoardImported = made.json();
    assert_eq!(made.board.title, "업무 목록");
    assert_eq!(made.imported_count, 3);
    assert_eq!(made.skipped_empty_rows, 1, "the blank line between rows");
    let status = named(&made.board, "상태");
    let labels = status.options.iter().map(|option| option.label.as_str());
    let labels: Vec<&str> = labels.collect();
    assert_eq!(labels, ["할 일", "진행 중"]);
    let views = format!("{TEST_WS}/boards/{}/views", made.board_id);
    let views: Vec<Value> = ts.client.get(&views).await.json();
    let kinds = views
        .iter()
        .filter_map(|view| view["fields"]["viewType"].as_str());
    let (kinds, both): (Vec<&str>, _) = (kinds.collect(), ["table", "board"]);
    assert_eq!(kinds, both, "a table, then a kanban of the first select");
    assert_eq!(views[0]["id"], made.view_id);
    assert_eq!(views[1]["fields"]["groupBy"], json!(status.id));

    let cards = cards_of(&ts.client, &made.board_id).await;
    let first = cards.iter().find(|card| card.title == "첫 카드");
    let first = first.expect("the first row");
    let of = |name: &str| first.properties[&named(&made.board, name).id].clone();
    assert_eq!(of("점수"), json!("1200"));
    assert_eq!(of("마감"), json!({"from": "2026-03-05"}));
    assert_eq!(of("완료"), json!("true"));
    assert_eq!(first.properties[&status.id], json!(status.options[0].id));
    let numbers: Vec<Option<u32>> = {
        let mut numbers: Vec<_> = cards.iter().map(|card| card.number).collect();
        numbers.sort_unstable();
        numbers
    };
    assert_eq!(numbers, [Some(1), Some(2), Some(3)], "numbered in turn");

    let (cp949, _, unmappable) = encoding_rs::EUC_KR.encode("이름,메모\n홍길동,안녕하세요\n");
    assert!(!unmappable);
    let previewed: SpreadsheetPreview =
        preview(&ts.client, "명단.csv", cp949.to_vec()).await.json();
    let encoding = serde_json::to_value(previewed.encoding).expect("json");
    assert_eq!(encoding, "euc-kr");
    assert_eq!(previewed.headers, ["이름", "메모"]);
    assert_eq!(previewed.sample_rows, [["홍길동", "안녕하세요"]]);

    let tsv = "Name\tPoints\tLink\nAnn\t1\thttps://example.com\nBo\t2\thttp://example.org\n";
    let previewed: SpreadsheetPreview = preview(&ts.client, "scores.tsv", tsv.into()).await.json();
    assert_eq!(serde_json::to_value(previewed.format).expect("json"), "tsv");
    assert_eq!(
        column_types(&previewed)[1..],
        [
            ("newProperty".to_owned(), PropertyType::Number),
            ("newProperty".to_owned(), PropertyType::Url),
        ]
    );
    ts.teardown().await;
}

fn workbook() -> Vec<u8> {
    let styles = xlsx_styles(&[Ok(0), Ok(14), Err("yyyy-mm-dd hh:mm")]);
    let tasks = r#"
        <row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c><c r="D1" t="inlineStr"><is><t>Done</t></is></c><c r="F1" t="s"><v>3</v></c></row>
        <row r="2"><c r="A2" t="inlineStr"><is><t>Write the plan</t></is></c><c r="B2" s="1"><v>45000</v></c><c r="C2"><v>3</v></c><c r="D2" t="b"><v>1</v></c><c r="F2" t="s"><v>4</v></c></row>
        <row r="3"><c r="A3" t="s"><v>5</v></c><c r="B3" s="2"><v>45001.5</v></c><c r="C3" t="str"><f>C2*2</f><v>6</v></c><c r="D3" t="b"><v>0</v></c><c r="F3" t="s"><v>4</v></c></row>
    "#;
    build_xlsx(
        &[XlsxSheet::new("Notes", ""), XlsxSheet::new("Tasks", tasks)],
        XlsxParts {
            shared_strings: &["Task", "Due", "Effort", "Stage", "Doing", "Review the plan"],
            styles: Some(&styles),
            date1904: false,
        },
    )
}

#[tokio::test]
async fn a_workbook_sheet_makes_a_board_with_its_days_and_strings() {
    let ts = Setup::native().start().await.init_basic().await;
    let preview_response = preview(&ts.client, "plan.xlsx", workbook()).await;
    let raw_warnings = preview_response.value()["warnings"].clone();
    let previewed: SpreadsheetPreview = preview_response.json();
    assert_eq!(previewed.sheets, ["Notes", "Tasks"]);
    let selected = &previewed.selected_sheet;
    assert_eq!(selected, "Tasks", "the first sheet with cells");
    let headers = ["Task", "Due", "Effort", "Done", "E", "Stage"];
    assert_eq!(previewed.headers, headers);
    assert_eq!(
        previewed.sample_rows[1],
        [
            "Review the plan",
            "2023-03-16 12:00",
            "6",
            "FALSE",
            "",
            "Doing"
        ]
    );
    assert_eq!(
        raw_warnings,
        json!([
            {"code": "formulaValue", "count": 1},
            {"code": "headerMissing", "row": 1, "column": 4, "name": "E"},
        ]),
        "structured warning codes and values, with no prose message"
    );

    let notes = [("sheet", "Notes".to_owned())];
    let empty = send_form(&ts.client, PREVIEW, "plan.xlsx", workbook(), &notes).await;
    empty.check_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(empty.error_reason(), "spreadsheet_empty");
    let gone = [("sheet", "Gone".to_owned())];
    let missing = send_form(&ts.client, PREVIEW, "plan.xlsx", workbook(), &gone).await;
    assert_eq!(missing.error_reason(), "spreadsheet_sheet_missing");

    let options = json!({
        "sheet": "Tasks",
        "boardTitle": "  Plan  ",
        "columns": [
            {"column": 0, "target": "title"},
            {"column": 1, "target": "newProperty", "propertyType": "date"},
            {"column": 2, "target": "newProperty", "propertyType": "number", "name": "Points"},
            {"column": 3, "target": "newProperty", "propertyType": "checkbox"},
            {"column": 5, "target": "newProperty", "propertyType": "multiSelect"},
        ],
    });
    let made = import_board(&ts.client, "plan.xlsx", workbook(), Some(options)).await;
    made.check_created();
    let made: SpreadsheetBoardImported = made.json();
    assert_eq!(made.board.title, "Plan");
    let properties = &made.board.card_properties;
    let names: Vec<&str> = properties.iter().map(|def| def.name.as_str()).collect();
    assert_eq!(names, ["Due", "Points", "Done", "Stage"]);
    let cards = cards_of(&ts.client, &made.board_id).await;
    let second = cards.iter().find(|card| card.title == "Review the plan");
    let second = second.expect("row 3");
    let of = |name: &str| second.properties[&named(&made.board, name).id].clone();
    assert_eq!(of("Due"), json!({"from": "2023-03-16"}));
    assert_eq!(of("Points"), json!("6"));
    assert_eq!(of("Done"), json!("false"));
    let stage = named(&made.board, "Stage");
    assert_eq!(second.properties[&stage.id], json!([stage.options[0].id]));
    let views = format!("{TEST_WS}/boards/{}/views", made.board_id);
    let views: Vec<Value> = ts.client.get(&views).await.json();
    assert_eq!(views.len(), 1, "no select, no kanban");
    ts.teardown().await;
}

/// A board of the first user with a `select` property and one card.
async fn board_with_status(ts: &TestServer, visibility: ContainerVisibility) -> Container {
    let user_id = ts.client.me().await.id;
    let board = Container {
        workspace_id: TEST_WORKSPACE_ID.to_owned(),
        visibility,
        title: "Team".to_owned(),
        card_properties: vec![CardPropertyDefinition {
            options: vec![PropertyOption::new("todo", "Todo", PropertyColor::Gray)],
            ..CardPropertyDefinition::new(
                "status".to_owned(),
                "Status".to_owned(),
                PropertyType::Select,
            )
        }],
        ..Container::default()
    };
    let board = board_with_admin(ts, board, &user_id).await;
    let cards = format!("{TEST_WS}/boards/{}/cards", board.id);
    let card = json!({"title": "already there"});
    ts.client.post(&cards, &card).await.check_created();
    board
}

#[tokio::test]
async fn rows_are_added_to_a_board_with_the_options_and_properties_they_name() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let user_id = ts.client.me().await.id;
    let mut socket = WorkspaceSocket::subscribe(&ts, &ts.client, TEST_WORKSPACE_ID, &user_id).await;
    let csv = "Title,Status,Effort,Notes\nA,todo,1,**bold** note\nB,Blocked,2,\n,,,\n";
    let of_board = [("boardId", board.id.clone())];
    let previewed = send_form(&ts.client, PREVIEW, "more.csv", csv.into(), &of_board).await;
    previewed.check_ok();
    let options = json!({"columns": [
        {"column": 0, "target": "title"},
        {"column": 1, "target": "property", "propertyId": "status"},
        {"column": 2, "target": "newProperty", "propertyType": "number"},
        {"column": 3, "target": "body"},
    ]});
    let added = import_cards(&ts.client, &board.id, "more.csv", csv.into(), Some(options)).await;
    added.check_created();
    let added: SpreadsheetCardsImported = added.json();
    assert_eq!(added.imported_count, 2);
    let skipped = added.skipped_empty_rows;
    assert_eq!(skipped, 0, "a row of empty cells is no row");
    assert_eq!(added.added_property_ids.len(), 1);
    let status = &added.board.card_properties[0];
    let labels = status.options.iter().map(|option| option.label.as_str());
    let labels: Vec<&str> = labels.collect();
    let both = ["Todo", "Blocked"];
    assert_eq!(labels, both, "matched without case, and one added");

    socket
        .expect("containerChanged", "/container/id", &board.id)
        .await;
    for card_id in &added.created_card_ids {
        socket.expect("blockChanged", "/block/id", card_id).await;
    }

    let cards = cards_of(&ts.client, &board.id).await;
    let titles: Vec<&str> = cards.iter().map(|card| card.title.as_str()).collect();
    let in_order = ["already there", "A", "B"];
    assert_eq!(titles, in_order, "after the board's last card");
    assert_eq!(cards[1].properties["status"], json!("todo"));
    assert_eq!(cards[2].properties["status"], json!(status.options[1].id));
    let effort = &cards[2].properties[&added.added_property_ids[0]];
    assert_eq!(*effort, json!("2"));
    assert!(cards[1].has_body && !cards[2].has_body);

    // Rows that make no cards change nothing: not the properties they name either.
    let blank = "Title,Stage,Notes\n,,keep\n";
    let options = json!({"columns": [
        {"column": 0, "target": "title"},
        {"column": 1, "target": "newProperty", "propertyType": "select"},
        {"column": 2, "target": "skip"},
    ]});
    let none = import_cards(&ts.client, &board.id, "b.csv", blank.into(), Some(options)).await;
    none.check_created();
    let none: SpreadsheetCardsImported = none.json();
    assert_eq!((none.imported_count, none.skipped_empty_rows), (0, 1));
    assert_eq!(none.added_property_ids, Vec::<String>::new());
    assert_eq!(none.board.card_properties, added.board.card_properties);
    ts.teardown().await;
}

#[tokio::test]
async fn who_may_not_import_is_refused_and_a_board_elsewhere_is_not_there() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let csv = || b"Title\nrow\n".to_vec();

    let adding = async |client: &Client, board_id: &str, status| {
        let added = import_cards(client, board_id, "a.csv", csv(), None).await;
        added.check_status(status);
    };
    adding(&ts.anonymous(), &board.id, StatusCode::UNAUTHORIZED).await;
    // Not on the private board.
    adding(&ts.client2, &board.id, StatusCode::NOT_FOUND).await;
    let of_board = [("boardId", board.id.clone())];
    let peek = send_form(&ts.client2, PREVIEW, "a.csv", csv(), &of_board).await;
    peek.check_status(StatusCode::NOT_FOUND);
    let user2 = ts.client2.me().await.id;
    add_member(&ts, &member(&board.id, &user2, ContainerRole::Viewer)).await;
    let membership = format!("{TEST_WS}/containers/{}/members/{user2}", board.id);
    let set_role = async |role: ContainerRole| {
        let set = ts.client.put(&membership, &json!({"role": role})).await;
        set.check_ok();
    };
    for role in [ContainerRole::Viewer, ContainerRole::Commenter] {
        set_role(role).await;
        adding(&ts.client2, &board.id, StatusCode::FORBIDDEN).await;
    }
    set_role(ContainerRole::Editor).await;
    adding(&ts.client2, &board.id, StatusCode::CREATED).await;

    // A guest of the workspace makes no board.
    let guest = ts.add_user("sheet-guest").await;
    let guest_id = guest.me().await.id;
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{guest_id}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("the guest role is set");
    let peeked = preview(&guest, "a.csv", csv()).await;
    peeked.check_status(StatusCode::FORBIDDEN);
    let made = import_board(&guest, "a.csv", csv(), None).await;
    made.check_status(StatusCode::FORBIDDEN);

    // A board of a workspace the user is not in is not there, by either path.
    let stranger = ts.stranger_in(HIDDEN_WORKSPACE_ID).await;
    let mut hidden = Container {
        id: new_id(),
        workspace_id: HIDDEN_WORKSPACE_ID.to_owned(),
        visibility: ContainerVisibility::Open,
        ..Container::default()
    };
    let store = ts.app.store();
    let stored = store
        .insert_container_with_admin(&mut hidden, &stranger)
        .await;
    stored.expect("a board of a workspace the users are not in");
    adding(&ts.client, &hidden.id, StatusCode::NOT_FOUND).await;
    let elsewhere = format!(
        "/w/{HIDDEN_WORKSPACE_ID}/boards/{}/import-spreadsheet",
        hidden.id
    );
    let form = Form::new().part("file", Part::bytes(csv()).file_name("a.csv"));
    let request = ts.client.request(Method::POST, &elsewhere).multipart(form);
    let elsewhere = Client::send(request).await;
    elsewhere.check_status(StatusCode::NOT_FOUND);
    let cards = cards_of(&ts.client, &board.id).await.len();
    assert_eq!(cards, 2, "the editor's row alone");
    ts.teardown().await;
}

/// A workbook whose one sheet unpacks to more than an import reads, from a small file.
fn workbook_bomb() -> Vec<u8> {
    let padding = " ".repeat(33 * 1024 * 1024);
    let data = format!("<row><c t=\"inlineStr\"><is><t>x</t></is></c></row>{padding}");
    build_xlsx(&[XlsxSheet::new("S", &data)], XlsxParts::default())
}

#[tokio::test]
async fn files_past_a_bound_or_unreadable_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let refused = async |file_name: &str, bytes: Vec<u8>| {
        let answer = preview(&ts.client, file_name, bytes).await;
        answer.check_status(StatusCode::UNPROCESSABLE_ENTITY);
        answer.error_reason()
    };
    let bomb = workbook_bomb();
    assert!(bomb.len() < 1024 * 1024, "the bomb packs small");
    let (too_large, unsupported) = ("spreadsheet_too_large", "spreadsheet_unsupported");
    assert_eq!(refused("bomb.xlsx", bomb).await, too_large);
    let tall: String = std::iter::once("Title\n".to_owned())
        .chain((0..=5_000).map(|row| format!("row {row}\n")))
        .collect();
    assert_eq!(refused("tall.csv", tall.into()).await, too_large);
    let wide: Vec<String> = (0..65).map(|column| format!("c{column}")).collect();
    assert_eq!(refused("wide.csv", wide.join(",").into()).await, too_large);
    let cell = format!("Title\n{}\n", "x".repeat(64 * 1024 + 1));
    assert_eq!(refused("cell.csv", cell.into()).await, too_large);
    let legacy = build_cfb_v3(&[("Workbook", b"BIFF".as_slice())], None);
    assert_eq!(refused("old.xls", legacy).await, unsupported);
    let encrypted = build_cfb_v3(
        &[
            ("EncryptionInfo", b"info".as_slice()),
            ("EncryptedPackage", b"secret".as_slice()),
        ],
        None,
    );
    let locked = refused("locked.xlsx", encrypted).await;
    assert_eq!(locked, "spreadsheet_encrypted");
    let document = build_zip(&[("word/document.xml", b"<w:document/>".as_slice())]);
    assert_eq!(refused("note.xlsx", document).await, unsupported);
    assert_eq!(refused("scan.pdf", b"%PDF-1.7".to_vec()).await, unsupported);
    let (odd, blank) = (vec![0xff, 0xff, b'\n'], b"\n , \n".to_vec());
    assert_eq!(refused("odd.csv", odd).await, "spreadsheet_unreadable");
    assert_eq!(refused("blank.csv", blank).await, "spreadsheet_empty");

    let huge = vec![b'a'; 16 * 1024 * 1024 + 1];
    let too_big = preview(&ts.client, "huge.csv", huge).await;
    too_big.check_status(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(too_big.error_reason(), "file_too_large");
    let import = format!("{TEST_WS}{IMPORT}");
    let not_multipart = ts.client.post(&import, &json!({})).await;
    not_multipart.check_bad_request();
    ts.teardown().await;
}

#[tokio::test]
async fn mappings_that_name_no_column_or_property_are_refused() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let csv = || b"Title,Who\nrow,Ann\n".to_vec();
    let refused_at = async |answer: ApiResponse| {
        answer.check_bad_request();
        answer.refused_at()
    };
    let past_the_sheet = json!({"columns": [{"column": 7, "target": "title"}]});
    let answer = import_board(&ts.client, "a.csv", csv(), Some(past_the_sheet)).await;
    assert_eq!(refused_at(answer).await, "/columns/0");
    let two_titles = json!({"columns": [
        {"column": 0, "target": "title"},
        {"column": 1, "target": "title"},
    ]});
    let answer = import_board(&ts.client, "a.csv", csv(), Some(two_titles)).await;
    assert_eq!(refused_at(answer).await, "/columns/1");
    let property_of_nothing =
        json!({"columns": [{"column": 1, "target": "property", "propertyId": "status"}]});
    let answer = import_board(&ts.client, "a.csv", csv(), Some(property_of_nothing)).await;
    let at = refused_at(answer).await;
    assert_eq!(at, "/columns/0", "a new board has no properties");
    let gone = json!({"columns": [{"column": 1, "target": "property", "propertyId": "gone"}]});
    let answer = import_cards(&ts.client, &board.id, "a.csv", csv(), Some(gone)).await;
    assert_eq!(refused_at(answer).await, "/columns/0");
    let person = json!({"columns": [
        {"column": 1, "target": "newProperty", "propertyType": "person"},
    ]});
    let answer = import_cards(&ts.client, &board.id, "a.csv", csv(), Some(person)).await;
    assert_eq!(refused_at(answer).await, "/columns/0");
    let extra = json!({"columns": [], "extra": true});
    let unknown = import_cards(&ts.client, &board.id, "a.csv", csv(), Some(extra)).await;
    unknown.check_bad_request();
    let cards = cards_of(&ts.client, &board.id).await.len();
    assert_eq!(cards, 1, "nothing was added");
    ts.teardown().await;
}

#[tokio::test]
async fn five_thousand_rows_are_added_in_one_write() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let csv: String = std::iter::once("Title,Status\n".to_owned())
        .chain((1..=5_000).map(|row| format!("row {row},{}\n", ["Todo", "Doing"][row % 2])))
        .collect();
    let options = json!({"columns": [
        {"column": 0, "target": "title"},
        {"column": 1, "target": "property", "propertyId": "status"},
    ]});
    let added = import_cards(&ts.client, &board.id, "many.csv", csv.into(), Some(options)).await;
    added.check_created();
    let added: SpreadsheetCardsImported = added.json();
    assert_eq!(added.imported_count, 5_000);
    assert_eq!(added.board.card_properties[0].options.len(), 2);
    let last = format!("{TEST_WS}/boards/{}/cards/by-number/5001", board.id);
    let last: Value = ts.client.get(&last).await.json();
    assert_eq!(
        last["title"], "row 5000",
        "numbered after the card that was there"
    );
    ts.teardown().await;
}

/// A writer that keeps adding a card to the board `board_id` while `importing` runs: how
/// long each write took, and the statuses of those that failed.
async fn write_while(
    client: &Client,
    board_id: &str,
    importing: &tokio::task::JoinHandle<ApiResponse>,
) -> (Vec<std::time::Duration>, Vec<StatusCode>) {
    let mut took = Vec::new();
    let mut failed = Vec::new();
    let path = format!("{TEST_WS}/boards/{board_id}/cards");
    while !importing.is_finished() {
        let started = std::time::Instant::now();
        let card = json!({"title": format!("beside {}", took.len())});
        let written = client.post(&path, &card).await;
        took.push(started.elapsed());
        if written.status != StatusCode::CREATED {
            failed.push(written.status);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    (took, failed)
}

/// What a writer beside an import of rows saw: how long the import took, how many
/// writes it made meanwhile and the longest.
struct Beside {
    import_took: std::time::Duration,
    writes: usize,
    longest: std::time::Duration,
}

/// Adds the rows of `csv` to `board` as `options` maps them while a writer keeps adding a
/// card to the same board, whose writers alone wait for the import. Every write beside
/// it is stored, and the import adds `rows` cards.
#[expect(clippy::print_stderr, reason = "the measurements are for the report")]
async fn import_beside(
    ts: &TestServer,
    board: &Container,
    csv: String,
    options: Value,
    rows: u32,
) -> Beside {
    let beside = board.id.clone();
    let started = std::time::Instant::now();
    let importing = {
        let (client, board_id) = (ts.client.clone(), board.id.clone());
        tokio::spawn(async move {
            import_cards(&client, &board_id, "many.csv", csv.into(), Some(options)).await
        })
    };
    let (took, failed) = write_while(&ts.client, &beside, &importing).await;
    let imported = importing.await.expect("the import ran");
    let import_took = started.elapsed();
    imported.check_created();
    let imported: SpreadsheetCardsImported = imported.json();
    assert_eq!(imported.imported_count, rows, "every row made a card");
    assert!(
        failed.is_empty(),
        "every write beside the import is stored: {failed:?}"
    );
    assert!(!took.is_empty(), "a write was made while the import ran");
    let beside = Beside {
        import_took,
        writes: took.len(),
        longest: took.iter().max().copied().unwrap_or_default(),
    };
    eprintln!(
        "{rows} rows: import {:?}, {} writes to the same board beside it, the longest {:?}",
        beside.import_took, beside.writes, beside.longest,
    );
    beside
}

#[tokio::test]
async fn a_writer_waits_briefly_while_five_thousand_rows_are_written() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let csv: String = std::iter::once("Title,Status,Note,Points,Due\n".to_owned())
        .chain((1..=5_000).map(|row| {
            format!(
                "row {row},{},a note of row {row} that says a little,{},2026-{:02}-{:02}\n",
                ["Todo", "Doing", "Done"][row % 3],
                row % 13,
                row % 12 + 1,
                row % 28 + 1
            )
        }))
        .collect();
    let options = json!({"columns": [
        {"column": 0, "target": "title"},
        {"column": 1, "target": "property", "propertyId": "status"},
        {"column": 2, "target": "newProperty", "propertyType": "text"},
        {"column": 3, "target": "newProperty", "propertyType": "number"},
        {"column": 4, "target": "newProperty", "propertyType": "date"},
    ]});
    let beside = import_beside(&ts, &board, csv, options, 5_000).await;
    // About a second alone on a fast machine in a debug build, ten among the other tests:
    // the bound is half the store's lock timeout, which the writes of one card at a time
    // went past (44-78 s of the board held).
    assert!(
        beside.longest < std::time::Duration::from_secs(30),
        "a writer waits well under the store's lock timeout, not {:?}",
        beside.longest
    );
    assert!(
        beside.import_took < std::time::Duration::from_secs(60),
        "the import is done within the store's lock timeout, not {:?}",
        beside.import_took
    );
    ts.teardown().await;
}

/// A sheet of `rows` rows and `columns` columns of 20 two-letter choices each, of 100
/// labels, mapped to new `multiSelect` properties: each card holds 800 bytes or so a
/// column, an option's identifier a choice.
fn choices_sheet(rows: usize, columns: usize) -> (String, Value) {
    let header: Vec<String> = (0..columns).map(|at| format!("Tags {at}")).collect();
    let lines = (0..rows).map(|row| {
        let cell: Vec<String> = (0..20)
            .map(|choice| format!("{:02}", (row + choice) % 100))
            .collect();
        vec![cell.join(";"); columns].join(",")
    });
    let csv = std::iter::once(header.join(","))
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n");
    let mapped: Vec<Value> = (0..columns)
        .map(|column| json!({"column": column, "target": "newProperty", "propertyType": "multiSelect"}))
        .collect();
    (csv, json!({"columns": mapped}))
}

#[tokio::test]
async fn the_most_the_bound_lets_cards_hold_is_written_while_a_writer_waits_briefly() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    // 5,000 cards of eight such columns hold some 31 MiB: just within the bound.
    let (csv, options) = choices_sheet(5_000, 8);
    let beside = import_beside(&ts, &board, csv, options, 5_000).await;
    assert!(
        beside.longest < std::time::Duration::from_secs(45),
        "a writer waits under the store's lock timeout, not {:?}",
        beside.longest
    );
    ts.teardown().await;
}

#[tokio::test]
async fn rows_whose_cards_hold_too_much_are_refused_before_anything_is_stored() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    // 700 cards of 63 such columns hold some 35 MiB.
    let (csv, options) = choices_sheet(700, 63);
    let mapped = Some(options.clone());
    let made = import_board(&ts.client, "wide.csv", csv.clone().into(), mapped).await;
    assert_eq!(made.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(made.error_reason(), "spreadsheet_too_large");
    let added = import_cards(&ts.client, &board.id, "wide.csv", csv.into(), Some(options)).await;
    assert_eq!(added.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(added.error_reason(), "spreadsheet_too_large");
    let after = format!("{TEST_WS}/containers/{}", board.id);
    let after: Container = ts.client.get(&after).await.json();
    assert_eq!(
        after.card_properties, board.card_properties,
        "no property was added"
    );
    let cards = cards_of(&ts.client, &board.id).await.len();
    assert_eq!(cards, 1, "no card was added");

    ts.teardown().await;
}

#[tokio::test]
async fn an_import_waits_for_none_of_the_users_others() {
    let ts = Setup::native().start().await.init_basic().await;
    let board = board_with_status(&ts, ContainerVisibility::Private).await;
    let user_id = ts.client.me().await.id;
    let options = json!({"columns": [{"column": 0, "target": "title"}]});
    let running = ts.app.start_import(&user_id).expect("an import's place");
    let (one, mapped) = (|| b"Title\nOne\n".to_vec(), || Some(options.clone()));
    let made = import_board(&ts.client, "a.csv", one(), mapped()).await;
    assert_eq!(made.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(made.error_reason(), "import_running");
    let added = import_cards(&ts.client, &board.id, "a.csv", one(), mapped()).await;
    assert_eq!(added.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(added.error_reason(), "import_running");
    let cards = cards_of(&ts.client, &board.id).await.len();
    assert_eq!(cards, 1, "no card was added");
    drop(running);
    let made = import_board(&ts.client, "a.csv", one(), mapped()).await;
    made.check_created();
    let added = import_cards(&ts.client, &board.id, "a.csv", one(), mapped()).await;
    added.check_created();
    ts.teardown().await;
}

#[tokio::test]
async fn a_new_board_of_five_thousand_rows_numbers_and_orders_them_as_the_rows() {
    let ts = Setup::native().start().await.init_basic().await;
    let csv: String = std::iter::once("Title,Stage\n".to_owned())
        .chain((1..=5_000).map(|row| format!("row {row},{}\n", ["Todo", "Done"][row % 2])))
        .collect();
    let made = import_board(&ts.client, "many.csv", csv.into(), None).await;
    made.check_created();
    let made: SpreadsheetBoardImported = made.json();
    assert_eq!(made.imported_count, 5_000);
    // The places of cards one after another grow too long past some 1,900: the board's
    // cards are placed anew, in the order of the rows.
    let mut last_order = String::new();
    for number in [1, 2, 1_899, 1_900, 1_901, 1_950, 2_500, 4_999, 5_000] {
        let card = format!(
            "{TEST_WS}/boards/{}/cards/by-number/{number}",
            made.board_id
        );
        let card: Card = ts.client.get(&card).await.json();
        assert_eq!(card.title, format!("row {number}"), "numbered as the rows");
        assert!(
            card.order > last_order,
            "card {number} comes after the one before"
        );
        assert!(
            card.order.len() <= 32,
            "a place of {} characters",
            card.order.len()
        );
        last_order = card.order;
    }
    ts.teardown().await;
}

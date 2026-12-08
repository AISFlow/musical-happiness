//! Integration tests for a trip as a workbook: the template, a workbook filled in as a
//! person fills it in, the export written back over its trip unchanged, and the
//! workbooks refused (corrupt, a ZIP bomb, no trip's); and the offline exports of the
//! notes' places (`.gpx`, `.geojson`, `.ics`).

use std::fmt::Write as _;
use std::io::{Cursor, Write as _};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use fvoci_model::{Body, TripImportResult, TripSnapshot};
use reqwest::StatusCode;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::common::{Client, ROOT_WORKSPACE_ID, ROOT_WS, Setup, carried_out};
use crate::fake_geo::FakeGeo;

/// A worksheet of inline-string cells, `None` for a cell left empty.
fn sheet_xml(rows: &[&[Option<&str>]]) -> String {
    let mut xml = String::from("<worksheet><sheetData>");
    for (r, cells) in rows.iter().enumerate() {
        let _ = write!(xml, "<row r=\"{}\">", r + 1);
        for (c, cell) in cells.iter().enumerate() {
            if let Some(text) = cell {
                let col = char::from(b'A' + u8::try_from(c).expect("a column"));
                let _ = write!(
                    xml,
                    "<c r=\"{col}{}\" t=\"inlineStr\"><is><t>{text}</t></is></c>",
                    r + 1
                );
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str("</sheetData></worksheet>");
    xml
}

/// A workbook as a person fills in the template: a day of one place, a traveler and an
/// expense.
fn build_synthetic_xlsx() -> Vec<u8> {
    let workbook = r#"<workbook xmlns:r="r"><sheets>
<sheet name="00_안내" sheetId="1" r:id="rId1"/><sheet name="1_일정_노트" sheetId="2" r:id="rId2"/>
<sheet name="2_경비_정산" sheetId="3" r:id="rId3"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Target="worksheets/sheet3.xml"/></Relationships>"#;
    let guide = sheet_xml(&[&[Some("=EVIL()")]]);
    let notes = sheet_xml(&[
        &[
            Some("구분/날짜"),
            Some("시각"),
            Some("장소 또는 내용"),
            Some("지도 링크/좌표"),
            Some("체크(Y/N)"),
            Some("메모"),
        ],
        &[Some("2026-08-15"), None, Some("Canyon day")],
        &[
            None,
            Some("09:00"),
            Some("Mather Point"),
            Some("36.0617, -112.1079"),
            None,
            Some("sunrise"),
        ],
        &[None, None, Some("Book the shuttle"), None, Some("N")],
    ]);
    let money = sheet_xml(&[
        &[Some("여행 설정"), Some("값")],
        &[Some("여행 이름"), Some("Uploaded Canyon Plan")],
        &[Some("기준 통화"), Some("USD")],
        &[],
        &[Some("동행자"), Some("역할")],
        &[Some("Alice"), Some("driver")],
        &[],
        &[
            Some("날짜"),
            Some("내역"),
            Some("분류"),
            Some("결제자"),
            Some("금액"),
            Some("통화"),
        ],
        &[
            Some("2026-08-15"),
            Some("Dinner"),
            Some("식비"),
            Some("Alice"),
            Some("45.50"),
            Some("USD"),
        ],
    ]);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        for (name, body) in [
            ("xl/workbook.xml", workbook.to_owned()),
            ("xl/_rels/workbook.xml.rels", rels.to_owned()),
            ("xl/worksheets/sheet1.xml", guide),
            ("xl/worksheets/sheet2.xml", notes),
            ("xl/worksheets/sheet3.xml", money),
        ] {
            zw.start_file(name, SimpleFileOptions::default())
                .expect("start entry");
            zw.write_all(body.as_bytes()).expect("write entry");
        }
        zw.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn build_zip_bomb_xlsx() -> Vec<u8> {
    let huge = vec![b' '; 36 * 1024 * 1024];
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("xl/workbook.xml", opts).expect("wb");
        zw.write_all(b"<workbook><sheets><sheet name=\"S1\" r:id=\"rId1\"/></sheets></workbook>")
            .expect("wb");
        zw.start_file("xl/sharedStrings.xml", opts).expect("ss");
        zw.write_all(&huge).expect("huge");
        zw.finish().expect("finish");
    }
    cursor.into_inner()
}

/// Sends `bytes` as the workbook of `method` `path`.
pub(crate) async fn send_workbook(
    client: &Client,
    method: reqwest::Method,
    path: &str,
    bytes: Vec<u8>,
) -> crate::common::ApiResponse {
    let form = Form::new().part("file", Part::bytes(bytes).file_name("canyon-plan.xlsx"));
    Client::send(client.request(method, path).multipart(form)).await
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one trip's files in a row: each export, then each workbook taken or refused"
)]
async fn trip_exports_and_xlsx_import_with_zip_bomb_rejection() {
    let fake_geo = FakeGeo::start().await;
    let ts = Setup::local_mode()
        .geo(fake_geo.settings())
        .start()
        .await
        .init_basic()
        .await;
    let import = format!("{ROOT_WS}/trips/import-xlsx");
    let post = reqwest::Method::POST;
    let imported: TripImportResult =
        send_workbook(&ts.client, post.clone(), &import, build_synthetic_xlsx())
            .await
            .created_json();
    assert_eq!(
        imported.container.title, "Uploaded Canyon Plan",
        "sheet title"
    );
    let counts = &imported.counts;
    assert_eq!(
        (
            counts.travelers,
            counts.notes,
            counts.lines,
            counts.expenses
        ),
        (1, 1, 2, 1)
    );
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);

    // Offline GPX, GeoJSON, and ICS exports of the notes' places, with ZERO outbound calls.
    fake_geo.clear();
    let base = format!("{ROOT_WS}/trips/{}", imported.container.id);
    let gpx = ts.client.get(&format!("{base}/export.gpx")).await;
    gpx.check_ok();
    assert!(
        gpx.text()
            .contains("<wpt lat=\"36.061700\" lon=\"-112.107900\">"),
        "GPX wpt"
    );
    let geojson = ts.client.get(&format!("{base}/export.geojson")).await;
    geojson.check_ok();
    let gj: Value = geojson.value();
    assert_eq!(gj["type"], "FeatureCollection", "GeoJSON FeatureCollection");
    assert_eq!(
        gj["features"][0]["geometry"]["coordinates"][0], -112.1079,
        "GeoJSON lon"
    );
    let ics = ts.client.get(&format!("{base}/export.ics")).await;
    ics.check_ok();
    assert!(
        ics.text().contains("GEO:36.061700;-112.107900\r\n"),
        "ICS GEO"
    );
    assert!(
        ics.text().contains("DTSTART:20260815T090000\r\n"),
        "the line's time"
    );
    assert!(fake_geo.requests().is_empty(), "exports are 100% offline");

    // The template and the export are workbooks; the export written over the trip
    // changes nothing of it.
    let template = ts
        .client
        .get(&format!("{ROOT_WS}/trips/template.xlsx"))
        .await;
    template.check_ok();
    assert!(template.body.starts_with(b"PK"), "a ZIP");
    let xlsx_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    assert_eq!(template.header("content-type"), xlsx_type);
    let before: TripSnapshot = ts.client.get(&base).await.ok_json();
    let exported = ts.client.get(&format!("{base}/export.xlsx")).await;
    exported.check_ok();
    assert!(
        exported
            .header("content-disposition")
            .contains("Uploaded Canyon Plan.xlsx"),
        "named by the trip"
    );
    let replace = format!("{base}/import-xlsx");
    let replaced: TripImportResult = send_workbook(
        &ts.client,
        reqwest::Method::PUT,
        &replace,
        exported.body.clone(),
    )
    .await
    .ok_json();
    assert_eq!(replaced.counts, imported.counts, "the same rows");
    let after: TripSnapshot = ts.client.get(&base).await.ok_json();
    let shape = |snap: &TripSnapshot| -> Vec<(String, String, Option<String>, String)> {
        snap.notes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    n.title.clone(),
                    n.day_date.clone(),
                    n.body.as_ref().map_or_default(Body::text),
                )
            })
            .collect()
    };
    assert_eq!(
        shape(&after),
        shape(&before),
        "the notes, written over themselves"
    );
    let money = |snap: &TripSnapshot| -> Vec<(String, i64, String)> {
        snap.expenses
            .iter()
            .map(|e| (e.title.clone(), e.amount_minor, e.currency.clone()))
            .collect()
    };
    assert_eq!(money(&after), money(&before));
    assert_eq!(
        after.extracted_places, before.extracted_places,
        "the same places"
    );
    assert_eq!(after.settings.home_currency, "USD");

    // Malformed payloads, ZIP bombs and a workbook that is no trip's are 422.
    for (name, bytes) in [
        ("corrupt", b"not-a-zip".to_vec()),
        ("bomb", build_zip_bomb_xlsx()),
    ] {
        send_workbook(&ts.client, post.clone(), &import, bytes.clone())
            .await
            .check_status(StatusCode::UNPROCESSABLE_ENTITY);
        let answer = send_workbook(&ts.client, reqwest::Method::PUT, &replace, bytes).await;
        assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY, "{name}");
    }
    send_workbook(
        &ts.client,
        reqwest::Method::PUT,
        &replace,
        template.body.clone(),
    )
    .await
    .check_ok();
    let only_guide = with_sheets_named(&exported.body, &["00_안내"]);
    send_workbook(&ts.client, reqwest::Method::PUT, &replace, only_guide)
        .await
        .check_status(StatusCode::UNPROCESSABLE_ENTITY);
    ts.client2
        .get(&format!("{base}/export.xlsx"))
        .await
        .check_not_found();
    // Unauthorized editor gets 404/403 before buffering upload.
    send_workbook(
        &ts.client2,
        reqwest::Method::PUT,
        &replace,
        exported.body.clone(),
    )
    .await
    .check_not_found();
    ts.teardown().await;
}

fn build_replace_clearing_xlsx() -> Vec<u8> {
    let workbook = r#"<workbook xmlns:r="r"><sheets>
<sheet name="1_일정_노트" sheetId="1" r:id="rId1"/><sheet name="2_경비_정산" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Target="worksheets/sheet2.xml"/></Relationships>"#;
    let notes = sheet_xml(&[
        &[Some("구분/날짜"), Some("시각"), Some("장소 또는 내용")],
        &[Some("2026-07-01"), None, Some("Day 1")],
    ]);
    let money = sheet_xml(&[
        &[Some("여행 설정"), Some("값")],
        &[Some("시작일"), Some("2026-07-10")],
        &[Some("종료일")],
        &[Some("환율")],
        &[Some("예산(기준 통화)")],
    ]);
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut cursor);
        for (name, body) in [
            ("xl/workbook.xml", workbook.to_owned()),
            ("xl/_rels/workbook.xml.rels", rels.to_owned()),
            ("xl/worksheets/sheet1.xml", notes),
            ("xl/worksheets/sheet2.xml", money),
        ] {
            zw.start_file(name, SimpleFileOptions::default())
                .expect("start");
            zw.write_all(body.as_bytes()).expect("write");
        }
        zw.finish().expect("finish");
    }
    cursor.into_inner()
}

/// Replacing a trip via `.xlsx` broadcasts trashed notes and comments as `blockDeleted`
/// (not `blockChanged`) and clears `endDate`/`budgetHomeMinor` without creating inverted dates.
#[tokio::test]
async fn replace_trip_from_xlsx_broadcasts_deletions_and_clears_settings() {
    let ts = Setup::local_mode().start().await.init_basic().await;
    let trip = crate::trips::create_trip(&ts.client, ROOT_WS, "WS Replace", "private").await;
    let base = format!("{ROOT_WS}/trips/{}", trip.id);
    ts.client
        .put(
            &format!("{base}/settings"),
            &json!({
                "startDate": "2026-07-01",
                "endDate": "2026-07-05",
                "budgetHomeMinor": 100_000,
                "exchangeRates": { "USD": 1350.0 },
            }),
        )
        .await
        .check_ok();
    let extra: fvoci_model::TripNote = ts
        .client
        .post(
            &format!("{base}/notes"),
            &json!({ "title": "Extra Day", "sectionKind": "day", "dayDate": "2026-07-04" }),
        )
        .await
        .created_json();
    let comment: Value = ts
        .client
        .post(
            &format!("{base}/notes/{}/comments", extra.id),
            &json!({ "body": crate::trips::lines_body(&["Gone with note"]) }),
        )
        .await
        .created_json();
    let comment_id = comment["id"].as_str().expect("comment id").to_owned();

    let mut socket = ts.client.connect_websocket().await;
    socket
        .send(Message::Text(
            json!({ "type": "subscribeWorkspace", "workspaceId": ROOT_WORKSPACE_ID })
                .to_string()
                .into(),
        ))
        .await
        .expect("subscribe");
    let _ = carried_out(ts.app.ws(), &mut socket).await;

    send_workbook(
        &ts.client,
        reqwest::Method::PUT,
        &format!("{base}/import-xlsx"),
        build_replace_clearing_xlsx(),
    )
    .await
    .check_ok();

    let after: TripSnapshot = ts.client.get(&base).await.ok_json();
    assert_eq!(after.settings.start_date.as_deref(), Some("2026-07-10"));
    assert_eq!(
        after.settings.end_date, None,
        "endDate cleared, not inverted"
    );
    assert_eq!(after.settings.budget_home_minor, None, "budget cleared");
    assert!(after.settings.exchange_rates.is_empty(), "rates cleared");

    let mut deleted_ids = Vec::new();
    let mut live_updates = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(Ok(Message::Text(text))) = socket.next().await {
            let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            if val["type"] == "blockChanged"
                && let Some(id) = val["block"]["id"].as_str()
                && (id == extra.id || id == comment_id)
            {
                if val["block"]["deletedAt"].as_i64().is_some() {
                    deleted_ids.push(id.to_owned());
                } else {
                    live_updates.push(id.to_owned());
                }
            }
            if deleted_ids.contains(&extra.id) && deleted_ids.contains(&comment_id) {
                break;
            }
        }
    })
    .await;
    assert!(
        live_updates.is_empty(),
        "trashed blocks must not broadcast as live updates: {live_updates:?}"
    );
    assert!(
        deleted_ids.contains(&extra.id) && deleted_ids.contains(&comment_id),
        "trashed note and comment broadcast with deletedAt tombstone: {deleted_ids:?}"
    );
    ts.teardown().await;
}

/// `bytes`, a workbook, with the workbook listing only the sheets `names`.
fn with_sheets_named(bytes: &[u8], names: &[&str]) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a workbook");
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut written = ZipWriter::new(&mut cursor);
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("an entry");
            let name = entry.name().expect("a name").into_owned();
            let mut body = String::new();
            std::io::Read::read_to_string(&mut entry, &mut body).expect("text");
            if name == "xl/workbook.xml" {
                let sheets = names
                    .iter()
                    .enumerate()
                    .fold(String::new(), |mut out, (i, sheet)| {
                        let n = i + 1;
                        let _ = write!(
                            out,
                            "<sheet name=\"{sheet}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"
                        );
                        out
                    });
                let (head, rest) = body.split_once("<sheets>").expect("sheets");
                let (_, tail) = rest.split_once("</sheets>").expect("sheets end");
                body = format!("{head}<sheets>{sheets}</sheets>{tail}");
            }
            written
                .start_file(name, SimpleFileOptions::default())
                .expect("entry");
            written.write_all(body.as_bytes()).expect("written");
        }
        written.finish().expect("finished");
    }
    cursor.into_inner()
}

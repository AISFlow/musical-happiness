//! The server's import slots are one pool whatever the importer. An import takes its
//! slot before its file is read, and holds it while the file comes at a large body's
//! pace: a sender that stalls is cut off and gives the slot back.

use std::time::Duration;

use bytes::Bytes;
use futures_util::stream;
use reqwest::multipart::{Form, Part};
use reqwest::{Method, StatusCode};
use tokio::sync::mpsc;

use crate::common::{ApiResponse, Client, ROOT_WS, Setup, TEST_WS};
use crate::trips_xlsx::{build_synthetic_xlsx, send_workbook};

/// Sends an OPML file of one feed to the reader's import.
async fn import_opml(client: &Client) -> ApiResponse {
    let opml = "<?xml version=\"1.0\"?><opml version=\"2.0\"><body>\
                <outline type=\"rss\" text=\"Feed\" xmlUrl=\"https://example.com/feed.xml\"/>\
                </body></opml>";
    let part = Part::bytes(opml.as_bytes().to_vec()).file_name("feeds.opml");
    let request = client.request(Method::POST, &format!("{TEST_WS}/reader/import-opml"));
    Client::send(request.multipart(Form::new().part("file", part))).await
}

#[tokio::test]
async fn importers_of_two_kinds_share_the_servers_slots() {
    let ts = Setup::local_mode()
        .configure(|config| config.max_concurrent_imports = 1)
        .start()
        .await
        .init_basic()
        .await;
    let other = ts.client2.me().await;
    // Another user's import of an archive runs: it takes the server's one place.
    let running = ts.app.start_import(&other.id).expect("the server's place");
    let trips = format!("{ROOT_WS}/trips/import-xlsx");
    let workbook = send_workbook(&ts.client, Method::POST, &trips, build_synthetic_xlsx()).await;
    workbook.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(workbook.error_reason(), "server_imports_busy");
    let feeds = import_opml(&ts.client).await;
    feeds.check_status(StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(feeds.error_reason(), "server_imports_busy");
    drop(running);
    send_workbook(&ts.client, Method::POST, &trips, build_synthetic_xlsx())
        .await
        .check_status(StatusCode::CREATED);
    import_opml(&ts.client).await.check_ok();
    ts.teardown().await;
}

#[tokio::test]
async fn a_workbook_holds_a_server_slot_while_it_comes_and_gives_it_back_when_it_stalls() {
    let ts = Setup::local_mode()
        .configure(|config| config.max_concurrent_imports = 1)
        .start()
        .await
        .init_basic()
        .await;
    let me = ts.client.me().await;
    let other = ts.client2.me().await;
    let (tx, rx) = mpsc::channel::<Result<Bytes, std::io::Error>>(4);
    let body = reqwest::Body::wrap_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    let request = ts
        .client
        .request(Method::POST, &format!("{ROOT_WS}/trips/import-xlsx"))
        .header("Content-Type", "multipart/form-data; boundary=WORKBOOK")
        .body(body);
    let opening = "--WORKBOOK\r\nContent-Disposition: form-data; name=\"file\"; \
                   filename=\"plan.xlsx\"\r\nContent-Type: application/octet-stream\r\n\r\nPK";
    tx.send(Ok(Bytes::from(opening))).await.expect("sent");
    let sending = tokio::spawn(Client::send(request));
    // The import takes its user's place and one of the server's before the workbook is
    // read.
    tokio::time::timeout(Duration::from_secs(20), async {
        while ts.app.claim_import(&me.id).is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the workbook's import takes its places");
    let busy = ts
        .app
        .start_import(&other.id)
        .err()
        .map(|error| error.status());
    assert_eq!(
        busy,
        Some(429),
        "a workbook coming holds the server's one slot"
    );
    // It sends nothing more: cut off at a large body's pace, it gives the slot back.
    let cut = tokio::time::timeout(Duration::from_secs(25), sending)
        .await
        .expect("cut off within its pace")
        .expect("the request ends");
    assert_eq!(cut.status, StatusCode::REQUEST_TIMEOUT, "{}", cut.text());
    assert_eq!(cut.error_reason(), "request_too_slow");
    drop(tx);
    let started = ts.app.start_import(&other.id);
    assert!(started.is_ok(), "the slot was given back");
    drop(started);
    ts.teardown().await;
}

//! The hub's academic formats across two organizations: an Anki deck's, a bibliography's
//! and a cartridge's upload in one organization is no upload in the other, even for a
//! member of both; and the cards, library items and course an import makes in one are
//! none of the other's.

use std::io::{Cursor, Write as _};

use base64::Engine as _;
use reqwest::Method;
use serde_json::json;
use sha2::{Digest as _, Sha256};

use super::common::{Client, ROOT_WORKSPACE_ID, ROOT_WS};
use super::media::Scene;

const ENW: &str = "%0 Journal Article\n%A LeCun, Yann\n%T Organization A's paper\n%J Nature\n%D 2015\n%R 10.1038/nature14539\n";

const MANIFEST: &str = r#"<manifest><organizations><organization><item identifier="root"><item identifier="i1" identifierref="r1"><title>Organization A's unit</title></item></item></organization></organizations><resources><resource identifier="r1" type="webcontent" href="page.html"><file href="page.html"/></resource></resources></manifest>"#;

async fn upload(client: &Client, workspace: &str, name: &str, bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let meta = format!(
        "purpose {},filename {}",
        b64.encode("import"),
        b64.encode(name)
    );
    let opened = Client::send(
        client
            .request(Method::POST, &format!("/w/{workspace}/uploads"))
            .header("Tus-Resumable", "1.0.0")
            .header("Upload-Length", bytes.len().to_string())
            .header("Upload-Metadata", meta),
    )
    .await;
    opened.check_created();
    let id = opened.header("fvoci-upload-id");
    Client::send(
        client
            .request(Method::PATCH, &format!("/w/{workspace}/uploads/{id}"))
            .header("Tus-Resumable", "1.0.0")
            .header("Content-Type", "application/offset+octet-stream")
            .header("Upload-Offset", "0")
            .header(
                "Upload-Checksum",
                format!("sha256 {}", b64.encode(Sha256::digest(bytes))),
            )
            .body(bytes.to_vec()),
    )
    .await
    .check_no_content();
    id
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let options = zip::write::SimpleFileOptions::default();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("an entry");
        writer.write_all(bytes).expect("its bytes");
    }
    writer.finish().expect("a zip").into_inner()
}

fn deck() -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("fvoci-round2-apkg-{}", fvoci_model::new_id()));
    std::fs::create_dir_all(&dir).expect("a temp dir");
    let path = dir.join("collection.anki2");
    let conn = rusqlite::Connection::open(&path).expect("a collection");
    conn.execute_batch(
        r#"CREATE TABLE col (crt integer, models text, decks text);
           CREATE TABLE notes (id integer, mid integer, tags text, flds text);
           CREATE TABLE cards (id integer, nid integer, did integer, ord integer, type integer, queue integer, due integer, ivl integer, factor integer, reps integer, lapses integer);
           INSERT INTO col VALUES (1700000000, '{"1":{"type":0,"flds":[{"name":"Front","ord":0},{"name":"Back","ord":1}],"tmpls":[{"qfmt":"{{Front}}","afmt":"{{Back}}","ord":0}]}}', '{"1":{"name":"A deck"}}');
           INSERT INTO notes VALUES (1, 1, '', 'Organization A front' || char(31) || 'back');
           INSERT INTO cards VALUES (1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0);"#,
    )
    .expect("the deck");
    drop(conn);
    let bytes = std::fs::read(&path).expect("bytes");
    std::fs::remove_dir_all(&dir).expect("the deck's temp dir is removed");
    zip_of(&[("collection.anki2", &bytes)])
}

#[tokio::test]
async fn academic_imports_stay_in_the_organization_that_made_them() {
    let scene = Scene::new(None).await;
    let client = &scene.ts.client;
    let b_ws = format!("/w/{}", scene.b.workspace_id);
    let cartridge = zip_of(&[
        ("imsmanifest.xml", MANIFEST.as_bytes()),
        ("page.html", b"<p>A</p>"),
    ]);
    let uploads = [
        upload(client, ROOT_WORKSPACE_ID, "a.apkg", &deck()).await,
        upload(client, ROOT_WORKSPACE_ID, "a.enw", ENW.as_bytes()).await,
        upload(client, ROOT_WORKSPACE_ID, "a.imscc", &cartridge).await,
    ];
    for id in &uploads {
        // Neither the same member through the other organization nor a stranger has it.
        for path in ["inspect", "commit"] {
            client
                .post(
                    &format!("{b_ws}/migrations/{path}"),
                    &json!({ "uploadId": id }),
                )
                .await
                .check_not_found();
            scene
                .ts
                .client2
                .post(
                    &format!("{ROOT_WS}/migrations/{path}"),
                    &json!({ "uploadId": id }),
                )
                .await
                .check_not_found();
        }
    }
    let mut course = String::new();
    for id in &uploads {
        let committed = client
            .post(
                &format!("{ROOT_WS}/migrations/commit"),
                &json!({ "uploadId": id }),
            )
            .await
            .value();
        if let Some(made) = committed["createdContainers"][0]["id"].as_str()
            && committed["detectedFormat"] == "common_cartridge"
        {
            made.clone_into(&mut course);
        }
    }
    let in_a = client
        .get(&format!("{ROOT_WS}/learning/fsrs/cards"))
        .await
        .value();
    assert_eq!(in_a["totalCount"], 1, "{in_a}");
    let in_b = client
        .get(&format!("{b_ws}/learning/fsrs/cards"))
        .await
        .value();
    assert_eq!(
        in_b["totalCount"], 0,
        "organization B has none of A's cards: {in_b}"
    );
    let library_b = client.get(&format!("{b_ws}/library/items?scope=all")).await;
    library_b.check_ok();
    let library_b = library_b.value();
    assert!(
        !library_b.to_string().contains("Organization A's paper"),
        "{library_b}"
    );
    let library_a = client
        .get(&format!("{ROOT_WS}/library/items?scope=mine"))
        .await
        .value();
    assert!(
        library_a.to_string().contains("Organization A's paper"),
        "{library_a}"
    );
    assert!(!course.is_empty(), "the cartridge made a course");
    client
        .get(&format!("{b_ws}/courses/{course}/units"))
        .await
        .check_not_found();
    scene.ts.teardown().await;
}

//! Positive parity for taste and place catalogs: the collections, their entries with an
//! offline place, a cover photo put, served and taken off, and the recaps.

use reqwest::header::CONTENT_TYPE;
use reqwest::multipart::{Form, Part};
use serde_json::json;

use super::Case;

/// The leading bytes of a PNG, which is what the server knows a cover by.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";

pub(super) async fn exercise(case: &mut Case) {
    let catalog = case
        .run(
            "createCatalog",
            &[],
            json!({"title": format!("{} 맛집", case.label), "category": "dining", "icon": "🍜"}),
        )
        .await
        .value();
    let catalog_id = case.remember(&catalog, "id");
    let at_catalog = &[("catalogId", catalog_id.as_str())];
    case.present("listCatalogs", &[], &catalog_id).await;
    case.run("getCatalog", at_catalog, json!({})).await;
    case.run(
        "updateCatalog",
        at_catalog,
        json!({"description": "parity"}),
    )
    .await;
    case.run(
        "parseCatalogLocation",
        &[],
        json!({"text": "https://www.google.com/maps/place/Seoul/@37.5665,126.978,15z"}),
    )
    .await;
    let entry = case
        .run(
            "createCatalogEntry",
            at_catalog,
            json!({
                "title": format!("{} noodles", case.label),
                "ratingHalf": 9,
                "experiencedOn": "2026-05-01",
                "tags": ["parity"],
                "locationText": "37.5665, 126.9780",
            }),
        )
        .await
        .value();
    let entry_id = case.remember(&entry, "id");
    let at_entry = &[
        ("catalogId", catalog_id.as_str()),
        ("entryId", entry_id.as_str()),
    ];
    case.present("listCatalogEntries", at_catalog, &entry_id)
        .await;
    case.present("listWorkspaceCatalogEntries", &[], &entry_id)
        .await;
    case.run("getCatalogEntry", at_entry, json!({})).await;
    case.run(
        "updateCatalogEntry",
        at_entry,
        json!({"oneLiner": "parity"}),
    )
    .await;
    let upload = case
        .request("putCatalogEntryCover", at_entry)
        .header(CONTENT_TYPE, "image/png")
        .body(PNG.to_vec());
    case.send("putCatalogEntryCover", upload).await;
    let cover = case
        .send(
            "getCatalogEntryCover",
            case.request("getCatalogEntryCover", at_entry),
        )
        .await;
    assert!(cover.body.starts_with(b"\x89PNG"), "the cover is served");
    let places = r#"{"type":"FeatureCollection","features":[{"type":"Feature",
        "geometry":{"type":"Point","coordinates":[126.978,37.5665]},
        "properties":{"location":{"name":"City Hall"}}}]}"#;
    let form = Form::new()
        .part(
            "file",
            Part::bytes(places.as_bytes().to_vec()).file_name("Saved Places.json"),
        )
        .text("catalogId", catalog_id.clone());
    let request = case.request("importCatalogPlaces", &[]).multipart(form);
    let imported = case.send("importCatalogPlaces", request).await.value();
    assert_eq!(imported["added"], 1, "{imported}");
    case.run("getCatalogRecap", at_catalog, json!({})).await;
    case.run("getWorkspaceCatalogRecap", &[], json!({})).await;
    case.run("deleteCatalogEntryCover", at_entry, json!({}))
        .await;
    case.run("deleteCatalogEntry", at_entry, json!({})).await;
    case.run("deleteCatalog", at_catalog, json!({})).await;
}

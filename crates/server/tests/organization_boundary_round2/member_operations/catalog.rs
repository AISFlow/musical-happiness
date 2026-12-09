//! A catalog the plain member creates for the boundary sweep, with one entry and a cover
//! photo.

use reqwest::Method;
use serde_json::json;

use super::super::common::Client;
use super::text;

/// The leading bytes of a PNG, which is what the server knows a cover photo by.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0";

/// A catalog the member makes, and an entry of it with a cover photo: the member's own,
/// which the member may also take away.
pub(super) async fn member_catalog(member: &Client, at: &str) -> (String, String) {
    let catalog = member
        .post(
            &format!("{at}/catalogs"),
            &json!({"title": "Coffee", "category": "cafe_drink"}),
        )
        .await
        .value();
    let catalog = text(&catalog, "id");
    let entry = member
        .post(
            &format!("{at}/catalogs/{catalog}/entries"),
            &json!({"title": "Onion"}),
        )
        .await
        .value();
    let entry = text(&entry, "id");
    let cover = member
        .request(
            Method::PUT,
            &format!("{at}/catalogs/{catalog}/entries/{entry}/cover"),
        )
        .header("content-type", "image/png")
        .body(PNG.to_vec());
    Client::send(cover).await.check_ok();
    (catalog, entry)
}

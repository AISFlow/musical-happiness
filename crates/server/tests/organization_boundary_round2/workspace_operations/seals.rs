//! Positive parity for the revisions of a wiki page: compared, sealed, listed, verified,
//! counter-signed and given as a receipt, and for the starter templates.

use fvoci_store::Tenant;
use serde_json::json;

use super::super::common::TestServer;
use super::Case;

pub(super) async fn exercise(case: &mut Case, server: &TestServer) {
    let (wiki, page) = notebook_page(case).await;
    let (newer, older) = two_versions(case, &wiki, &page).await;
    seal_the_older(case, &wiki, &page, &older).await;
    sign_the_newer(case, server, &wiki, &page, &newer).await;
    let kit = case
        .run(
            "createStarterTemplate",
            &[],
            json!({"preset": "team_project"}),
        )
        .await
        .value();
    for container in kit["containers"].as_array().expect("the kit's containers") {
        case.remember(container, "id");
    }
}

/// A private wiki of the founder's with one page.
async fn notebook_page(case: &mut Case) -> (String, String) {
    let made = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("secret {} notebook", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki = case.remember(&made, "id");
    let page = case
        .run(
            "createPage",
            &[("wikiId", wiki.as_str())],
            json!({"title": "run log"}),
        )
        .await
        .value();
    let page = case.remember(&page, "id");
    (wiki, page)
}

/// Two versions of the page's body, written, listed and compared: the newer and the
/// older.
async fn two_versions(case: &mut Case, wiki: &str, page: &str) -> (String, String) {
    let of_page = &[("wikiId", wiki), ("pageId", page)];
    for said in ["first", "second"] {
        let read = case.present("getPage", of_page, page).await.value();
        let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": format!("secret {} {said} run", case.label)}]}]});
        case.run(
            "patchPage",
            of_page,
            json!({"readAt": read["updatedAt"], "body": body}),
        )
        .await;
    }
    let listed = case
        .run("getPageBodyVersions", of_page, json!({}))
        .await
        .value();
    let version_of = |at: usize| {
        listed[at]["version"]
            .as_i64()
            .expect("a version")
            .to_string()
    };
    let (newer, older) = (version_of(0), version_of(1));
    case.run(
        "getPageBodyVersionDiff",
        &[
            ("wikiId", wiki),
            ("pageId", page),
            ("fromVersion", older.as_str()),
            ("toVersion", newer.as_str()),
        ],
        json!({}),
    )
    .await;
    (newer, older)
}

/// The founder seals the older version, verifies the seal and takes its receipt.
async fn seal_the_older(case: &mut Case, wiki: &str, page: &str, older: &str) {
    let of_older = &[("wikiId", wiki), ("pageId", page), ("version", older)];
    let sealed = case
        .run(
            "sealPageBodyVersion",
            of_older,
            json!({"note": format!("secret {} seal", case.label)}),
        )
        .await
        .value();
    case.remember(&sealed, "id");
    let verified = case
        .run("verifyPageRevisionSeal", of_older, json!({}))
        .await
        .value();
    assert_eq!(verified["verified"], true, "{verified}");
    let receipt = case
        .run("downloadPageRevisionSealReceipt", of_older, json!({}))
        .await;
    assert!(
        receipt.text().contains(&case.org),
        "the receipt names its organization"
    );
}

/// The author may not counter-sign their own seal: another member seals the newer
/// version, the founder signs it, and both seals are listed.
async fn sign_the_newer(case: &mut Case, server: &TestServer, wiki: &str, page: &str, newer: &str) {
    let peer_seal = server
        .app
        .scoped(Tenant::org(&case.org).expect("an organization"))
        .seal_page_body_version(
            wiki,
            page,
            newer.parse().expect("a version"),
            &case.peer,
            "",
        )
        .await
        .expect("the other member seals the newer version");
    case.identifiers.push(peer_seal.id);
    case.run(
        "counterSignPageRevisionSeal",
        &[("wikiId", wiki), ("pageId", page), ("version", newer)],
        json!({"note": "checked"}),
    )
    .await;
    let seals = case
        .run(
            "listPageRevisionSeals",
            &[("wikiId", wiki), ("pageId", page)],
            json!({}),
        )
        .await
        .value();
    assert_eq!(seals.as_array().map(Vec::len), Some(2), "{seals}");
    assert_eq!(
        seals[0]["signOffs"][0]["reviewerId"], case.user,
        "the founder's counter-sign is on the newer seal"
    );
}

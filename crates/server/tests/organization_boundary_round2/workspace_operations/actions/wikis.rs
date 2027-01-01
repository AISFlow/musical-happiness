//! The wikis of the workspace and their pages: made, read, changed, commented on and
//! brought back from the trash.

use fvoci_server::file_text::fixtures::build_simple_docx;
use reqwest::multipart::{Form, Part};
use serde_json::json;

use super::super::Case;
use super::said;

/// A wiki of the founder's, listed among the wikis and read as a board is.
pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("secret {} wiki", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki = case.remember(&made, "id");
    assert_eq!(made["kind"], "wiki", "a wiki is made as one");
    case.present("getWikis", &[], &wiki).await;
    case.present("getContainer", &[("containerId", &wiki)], &wiki)
        .await;
    pages(case, &wiki).await;
}

/// Pages of the wiki, one below the other: made, listed, read, changed, moved,
/// deleted, found in the trash and brought back.
async fn pages(case: &mut Case, wiki: &str) {
    let at = &[("wikiId", wiki)];
    let title = format!("secret {} page", case.label);
    let page = case.make("createPage", at, json!({"title": title})).await;
    let below = case
        .make(
            "createPage",
            at,
            json!({"title": "below", "parentId": page}),
        )
        .await;
    let doc_bytes = build_simple_docx(&[&format!("secret {} imported doc", case.label)]);
    let import_request = case.request("importPage", at).multipart(
        Form::new()
            .part("file", Part::bytes(doc_bytes).file_name("note.docx"))
            .text("title", format!("secret {} imported", case.label))
            .text("parentId", page.clone()),
    );
    let imported = case.send("importPage", import_request).await.value();
    let _ = case.remember(&imported, "id");
    case.present("getPageTree", at, &page).await;
    let of_page = &[("wikiId", wiki), ("pageId", page.as_str())];
    case.present("getPage", of_page, &page).await;
    // What a body names is told of this organization's page, and of nothing that the
    // other organization made.
    let mut named = vec![page.clone()];
    named.extend(
        case.forbidden
            .iter()
            .filter(|theirs| fvoci_model::is_id(theirs))
            .take(50)
            .cloned(),
    );
    let told = case
        .run("resolveReferences", &[], json!(named))
        .await
        .value();
    let told: Vec<&str> = told
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|linked| linked["id"].as_str())
        .collect();
    assert_eq!(told, [page.as_str()], "what the references name");
    case.present("searchReferences", &[], &page).await;
    case.run("getReferencesTo", &[("blockId", page.as_str())], json!({}))
        .await;
    case.run("patchPage", of_page, json!({"title": "changed page"}))
        .await;
    page_comments(case, wiki, &page).await;
    page_versions(case, wiki, &page).await;
    let of_below = &[("wikiId", wiki), ("pageId", below.as_str())];
    case.run("movePage", of_below, json!({"parentId": ""}))
        .await;
    case.run("duplicatePage", of_below, json!({"title": "a copy"}))
        .await;
    case.run("deletePage", of_below, json!({})).await;
    case.present("getDeletedPages", at, &below).await;
    case.run("restorePage", of_below, json!({})).await;
    case.run("deletePage", of_below, json!({})).await;
}

/// The versions of the page's body: two written, listed, the older read and gone back
/// to, which writes it to the page again.
async fn page_versions(case: &mut Case, wiki: &str, page: &str) {
    let of_page = &[("wikiId", wiki), ("pageId", page)];
    for said in ["first", "second"] {
        let read = case.present("getPage", of_page, page).await.value();
        let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": format!("secret {} {said} body", case.label)}]}]});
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
    let version = listed[1]["version"]
        .as_i64()
        .expect("an older version")
        .to_string();
    let of_version = &[
        ("wikiId", wiki),
        ("pageId", page),
        ("version", version.as_str()),
    ];
    case.run("getPageBodyVersion", of_version, json!({})).await;
    case.run("restorePageBodyVersion", of_version, json!({}))
        .await;
    case.run("keepPageBodyVersion", of_page, json!({})).await;
}

/// A comment on the page: written, listed, changed, its versions read, deleted and
/// brought back.
async fn page_comments(case: &mut Case, wiki: &str, page: &str) {
    let of_page = &[("wikiId", wiki), ("pageId", page)];
    let body = said(&format!("secret {} comment", case.label));
    let made = case
        .run("createPageComment", of_page, json!({ "body": body }))
        .await
        .value();
    let comment = case.remember(&made, "id");
    case.present("getPageComments", of_page, &comment).await;
    let of_comment = &[
        ("wikiId", wiki),
        ("pageId", page),
        ("commentId", comment.as_str()),
    ];
    let change = json!({"body": said("changed comment"), "readAt": made["updatedAt"]});
    case.run("patchPageComment", of_comment, change).await;
    case.run("getPageCommentVersions", of_comment, json!({}))
        .await;
    case.run("deletePageComment", of_comment, json!({})).await;
    case.run("restorePageComment", of_comment, json!({})).await;
}

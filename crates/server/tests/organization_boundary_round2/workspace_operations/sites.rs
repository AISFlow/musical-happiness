//! A wiki of the founder's published as a site: its settings, what anybody reads and
//! finds of it, the file its page shows, and its copy into the founder's own workspace;
//! all of this organization, and naming nobody.

use reqwest::multipart::{Form, Part};
use serde_json::json;

use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("{} site wiki", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki = case.remember(&made, "id");
    let made = case
        .run(
            "createPage",
            &[("wikiId", wiki.as_str())],
            json!({"title": format!("{} site page", case.label)}),
        )
        .await
        .value();
    let page = case.remember(&made, "id");
    let at = &[("containerId", wiki.as_str())];
    let request = case.request("uploadFile", at).multipart(Form::new().part(
        "file",
        Part::bytes(format!("{} site file", case.label).into_bytes()).file_name("site.txt"),
    ));
    let uploaded = case.send("uploadFile", request).await.value();
    let file = case.remember(&uploaded, "fileId");
    // The page shows the file: a site serves only the files its pages show.
    let shown = json!({"type": "doc", "content": [{"type": "file", "attrs": {"fileId": file}}]});
    let of_page = &[("wikiId", wiki.as_str()), ("pageId", page.as_str())];
    let patch = json!({"readAt": made["updatedAt"], "body": shown});
    case.run("patchPage", of_page, patch).await;

    case.run("getPublicSiteSettings", at, json!({})).await;
    let slug = format!("{}-site", case.label);
    let site = json!({"slug": slug, "enabled": true, "allowTemplateClone": true});
    case.run("setPublicSiteSettings", at, site).await;
    let of_site = &[("slug", slug.as_str())];
    for (operation, params, expected) in [
        ("getPublicSite", &of_site[..], &page),
        (
            "getPublicSitePage",
            &[("slug", slug.as_str()), ("pageId", page.as_str())][..],
            &page,
        ),
    ] {
        let response = case.run(operation, params, json!({})).await;
        assert!(
            response.text().contains(expected.as_str()),
            "{operation} returns its own content"
        );
        assert!(
            !response.text().contains(&case.user),
            "{operation} names nobody"
        );
    }
    let of_file = &[("slug", slug.as_str()), ("fileId", file.as_str())];
    case.run("getPublicSiteFile", of_file, json!({})).await;
    let request = super::with_query(case.request("searchPublicSite", of_site), "q", "site");
    let found = case.send("searchPublicSite", request).await;
    assert!(found.text().contains(&page), "the search finds the page");
    let into = json!({"workspaceId": case.workspace});
    let copied = case.run("clonePublicSite", of_site, into).await.value();
    case.remember(&copied["container"], "id");
    case.run("deletePublicSiteSettings", at, json!({})).await;
}

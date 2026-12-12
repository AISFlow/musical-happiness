//! What a founder knows of the notes of their wikis and the canvas of their boards: the
//! front matter of a page, a page made for a link by title, a mention linked, a question
//! of the notes, a vault exported and imported, and a canvas exported and imported, each
//! of this organization alone.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

use super::super::routes::archive_entries;
use super::Case;

pub(super) async fn exercise(case: &mut Case) {
    let made = case
        .run(
            "createWiki",
            &[],
            json!({"title": format!("secret {} vault", case.label), "visibility": "private"}),
        )
        .await
        .value();
    let wiki = case.remember(&made, "id");
    let title = format!("secret {} ledger", case.label);
    let page = page(case, &wiki, &title).await;
    let of_page = &[("wikiId", wiki.as_str()), ("pageId", page.as_str())];
    let front_matter = json!({
        "aliases": [format!("{} books", case.label)],
        "tags": ["work/q3"],
        "properties": [{"key": "score", "type": "number", "value": 3}],
    });
    case.run("putPageProperties", of_page, front_matter).await;
    case.present("getPageProperties", of_page, "work/q3").await;
    case.present("queryNotes", &[], &page).await;
    mentions(case, &wiki, &page, &title).await;
    let at = &[("wikiId", wiki.as_str())];
    let stub = case
        .run(
            "createPageFromStub",
            at,
            json!({"title": format!("secret {} stub", case.label)}),
        )
        .await
        .value();
    let _ = case.remember(&stub["page"], "id");
    vault(case, &wiki).await;
    canvas(case).await;
}

/// A page of the wiki called `title`; its identifier.
async fn page(case: &mut Case, wiki: &str, title: &str) -> String {
    let made = case
        .run("createPage", &[("wikiId", wiki)], json!({"title": title}))
        .await
        .value();
    case.remember(&made, "id")
}

/// A page that says the title of another without linking it, found and linked.
async fn mentions(case: &mut Case, wiki: &str, page: &str, title: &str) {
    let source = self::page(case, wiki, &format!("secret {} mentions", case.label)).await;
    let of_source = &[("wikiId", wiki), ("pageId", source.as_str())];
    let read = case.present("getPage", of_source, &source).await.value();
    let body = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": format!("the {title} is due")}]}]});
    case.run(
        "patchPage",
        of_source,
        json!({"readAt": read["updatedAt"], "body": body}),
    )
    .await;
    let of_target = &[("blockId", page)];
    case.present("getUnlinkedMentions", of_target, &source)
        .await;
    case.run(
        "linkUnlinkedMention",
        of_target,
        json!({"sourceId": source, "term": title}),
    )
    .await;
}

/// The wiki as a vault, of this organization's notes alone, imported as a wiki again.
async fn vault(case: &mut Case, wiki: &str) {
    let vault = case
        .run("exportObsidianVault", &[("wikiId", wiki)], json!({}))
        .await;
    assert!(vault.body.starts_with(b"PK"), "a vault is a ZIP");
    let entries = archive_entries(&vault.body);
    for (_, contents) in &entries {
        case.assert_is_ours("exported vault", contents);
    }
    assert!(
        entries
            .iter()
            .any(|(_, contents)| String::from_utf8_lossy(contents).contains("work/q3")),
        "the vault keeps the page's tags"
    );
    let meta = format!(
        "purpose {},filename {}",
        STANDARD.encode("import"),
        STANDARD.encode("vault.zip"),
    );
    let create = case
        .request("tusCreate", &[])
        .header("Tus-Resumable", "1.0.0")
        .header("Upload-Length", vault.body.len().to_string())
        .header("Upload-Metadata", meta);
    let upload = case
        .send("tusCreate", create)
        .await
        .header("fvoci-upload-id");
    case.identifiers.push(upload.clone());
    super::files::part(case, &upload, &vault.body).await;
    case.run(
        "importArchive",
        &[],
        json!({"uploadId": upload, "format": "obsidian"}),
    )
    .await;
}

/// A canvas of two cards imported onto a board's canvas view, and the view exported.
async fn canvas(case: &mut Case) {
    let made = case
        .run(
            "createBoard",
            &[],
            json!({"title": format!("secret {} canvas board", case.label), "visibility": "open"}),
        )
        .await
        .value();
    let board = case.remember(&made, "id");
    let at = &[("boardId", board.as_str())];
    let view = case
        .run(
            "createBoardView",
            at,
            json!({"title": format!("secret {} canvas", case.label), "viewType": "canvas"}),
        )
        .await
        .value();
    let view = case.remember(&view["view"], "id");
    let canvas = json!({
        "nodes": [
            {"id": "a", "type": "text", "x": 0, "y": 0, "width": 220, "height": 76,
             "text": format!("# secret {} idea\n\nwords", case.label)},
            {"id": "b", "type": "link", "x": 300, "y": 0, "width": 220, "height": 76,
             "url": "https://example.test"},
        ],
        "edges": [{"id": "e", "fromNode": "a", "toNode": "b"}],
    });
    let request =
        super::with_query(case.request("importCanvas", at), "viewId", &view).json(&canvas);
    let imported = case.send("importCanvas", request).await.value();
    assert_eq!(imported["skippedNodes"], 1, "{imported}");
    assert_eq!(imported["placed"], true, "{imported}");
    let card = imported["createdCardIds"][0]
        .as_str()
        .expect("a card")
        .to_owned();
    case.identifiers.push(card.clone());
    let of_view = &[("boardId", board.as_str()), ("viewId", view.as_str())];
    case.present("exportCanvas", of_view, &card).await;
}

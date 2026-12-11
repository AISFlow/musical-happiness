//! Inline `[@citekey]` citations (Wave 28A): what a key names for each reader and never
//! for another, the backlinks a body's citations make and unmake as it is written, put in
//! the trash and brought back, `.bib`/`.ris` downloads, the Overleaf bundle, and the MCP
//! tools.

use std::io::{Cursor, Read as _};

use fvoci_model::{ContainerMember, ContainerRole, ContainerVisibility};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::collab::{editing, joined, paragraphs};
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::mcp::{agent_of, called};

/// Imports `text` (BibTeX or RIS) into `client`'s library: the items made.
async fn imported(client: &Client, text: &str, format: &str) -> Vec<Value> {
    let answer: Value = Client::send(
        client
            .request(
                Method::POST,
                &format!("{TEST_WS}/library/import/bibliography?format={format}"),
            )
            .header("Content-Type", "text/plain")
            .body(text.to_owned()),
    )
    .await
    .ok_json();
    answer["items"].as_array().expect("items").clone()
}

fn cites(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]})
}

/// A card made by `client` on `board` with a body of `text`: its identifier.
async fn card_citing(client: &Client, board: &str, text: &str) -> Value {
    client
        .post(
            &format!("{TEST_WS}/boards/{board}/cards"),
            &json!({"title": "Notes", "body": cites(text)}),
        )
        .await
        .created_json()
}

async fn resolved(client: &Client, keys: &str) -> Value {
    client
        .get(&format!("{TEST_WS}/library/citekeys?keys={keys}"))
        .await
        .ok_json()
}

/// The backlinks `client` reads of their item `key`.
async fn backlinks(client: &Client, item_key: &str) -> Vec<Value> {
    let detail: Value = client
        .get(&format!("{TEST_WS}/library/items/{item_key}"))
        .await
        .ok_json();
    detail["backlinks"].as_array().expect("backlinks").clone()
}

fn blocks_of(links: &[Value]) -> Vec<&str> {
    links
        .iter()
        .map(|link| link["blockId"].as_str().expect("a block"))
        .collect()
}

/// Cited by a citation attached to `card_id` too, the card is one backlink of `item_key`,
/// as the paper's detail lists it.
async fn cited_by_an_attached_citation_too(client: &Client, card_id: &str, item_key: &str) {
    client
        .post(
            &format!("{TEST_WS}/cards/{card_id}/citations"),
            &json!({"itemKey": item_key, "page": 2}),
        )
        .await
        .check_created();
    assert_eq!(
        backlinks(client, item_key).await.len(),
        1,
        "one backlink of the card"
    );
    let listed: Value = client
        .get(&format!("{TEST_WS}/library/items"))
        .await
        .ok_json();
    assert_eq!(listed["items"][0]["backlinkCount"], 1, "{listed}");
}

/// `sharer`'s `item_key`, whose key `vaswani2017attention` `reader`'s `theirs` has shared
/// already, is shared under the next key and says so: `[@vaswani2017attention]` goes on
/// naming `theirs` for everyone.
async fn shared_under_a_taken_key(reader: &Client, sharer: &Client, theirs: &str, item_key: &str) {
    let answer: Value = sharer
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": item_key}], "visibility": "workspace"}),
        )
        .await
        .ok_json();
    assert_eq!(
        answer["rekeyed"],
        json!([{"libraryId": "users/1", "itemKey": item_key,
            "from": "vaswani2017attention", "to": "vaswani2017attention-b"}]),
        "{answer}"
    );
    for client in [reader, sharer] {
        let after = resolved(client, "vaswani2017attention").await;
        assert_eq!(
            after["citations"][0]["item"]["itemKey"],
            json!(theirs),
            "{after}"
        );
        // Neither has a private item of the key now: neither is told of one.
        assert!(
            after["citations"][0].get("shadowedOwn").is_none(),
            "{after}"
        );
    }
}

async fn open_board_with(ts: &TestServer, editor: &Client) -> String {
    let board = ts
        .create_board(TEST_WORKSPACE_ID, ContainerVisibility::Open)
        .await;
    ts.client
        .add_member_in(
            TEST_WORKSPACE_ID,
            &ContainerMember {
                container_id: board.id.clone(),
                user_id: editor.me().await.id,
                role: ContainerRole::Editor,
                synthetic: false,
                inherited_role: None,
            },
        )
        .await
        .check_ok();
    board.id
}

const ATTENTION: &str = "@article{vaswani2017attention,\n  title = {Attention Is All You Need},\n  author = {Vaswani, Ashish},\n  year = {2017}\n}\n";

/// Alice's private paper is named for Alice only: Bob, who cites its key, is told of
/// nothing, his own import of the paper takes the key as if hers were not there, and
/// once she shares it, hers is what the key names for him too (the store's
/// `citekeys` tests hold the suffixes).
#[tokio::test]
async fn a_key_names_only_what_its_reader_sees() {
    let ts = Setup::native().start().await.init_basic().await;
    let (alice, bob) = (&ts.client, &ts.client2);
    let items = imported(alice, ATTENTION, "bibtex").await;
    assert_eq!(
        items[0]["citekey"], "vaswani2017attention",
        "a key given is kept"
    );
    let alices = items[0]["itemKey"].as_str().expect("key").to_owned();
    let board = open_board_with(&ts, bob).await;
    let card = card_citing(
        bob,
        &board,
        "As shown [@vaswani2017attention; @nobody2020].",
    )
    .await;
    let card_id = card["id"].as_str().expect("id");

    let for_bob = resolved(bob, "vaswani2017attention,nobody2020").await;
    assert_eq!(
        for_bob,
        json!({"citations": [
            {"key": "vaswani2017attention", "item": null},
            {"key": "nobody2020", "item": null}
        ]})
    );
    let for_alice = resolved(alice, "VASWANI2017attention").await;
    assert_eq!(for_alice["citations"][0]["item"]["itemKey"], json!(alices));
    assert_eq!(
        for_alice["citations"][0]["item"]["title"],
        "Attention Is All You Need"
    );
    let links = backlinks(alice, &alices).await;
    assert_eq!(
        blocks_of(&links),
        [card_id],
        "Bob's card cites Alice's paper for her"
    );
    assert_eq!(links[0]["inline"], true);
    let listed: Value = alice
        .get(&format!("{TEST_WS}/library/items"))
        .await
        .ok_json();
    assert_eq!(listed["items"][0]["backlinkCount"], 1, "{listed}");
    cited_by_an_attached_citation_too(alice, card_id, &alices).await;

    let bib = bob
        .get(&format!(
            "{TEST_WS}/containers/{board}/blocks/{card_id}/bibliography?format=bibtex"
        ))
        .await;
    bib.check_ok();
    assert!(!bib.text().contains("Attention"), "{}", bib.text());
    let bobs = imported(bob, ATTENTION, "bibtex").await;
    assert_eq!(
        bobs[0]["citekey"], "vaswani2017attention",
        "her private key takes nothing"
    );

    let answer: Value = alice
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": alices}], "visibility": "workspace"}),
        )
        .await
        .ok_json();
    assert_eq!(answer["rekeyed"], json!([]), "no other is shared under it");
    let shared = resolved(bob, "vaswani2017attention").await;
    // Both items have the key; Bob's own is private, Alice's is the workspace's.
    assert_eq!(
        (
            &shared["citations"][0]["item"]["isOwner"],
            &shared["citations"][0]["item"]["visibility"]
        ),
        (&json!(false), &json!("workspace")),
        "shared first: {shared}"
    );
    // Bob is told that what he cited of his own now names the shared paper.
    assert_eq!(
        shared["citations"][0]["shadowedOwn"]["itemKey"], bobs[0]["itemKey"],
        "{shared}"
    );
    // BibTeX is what a bibliography is written in when no format is asked for.
    let bib = bob
        .get(&format!(
            "{TEST_WS}/containers/{board}/blocks/{card_id}/bibliography"
        ))
        .await;
    assert!(
        bib.text().contains("@misc{vaswani2017attention,"),
        "{}",
        bib.text()
    );
    // And told in the file he exports, which no one else reads.
    assert!(
        bib.text().contains(
            "% The key vaswani2017attention names the paper shared in this workspace; your \
             own \u{201c}Attention Is All You Need\u{201d} has it too."
        ),
        "{}",
        bib.text()
    );
    let bobs_key = bobs[0]["itemKey"].as_str().expect("key");
    shared_under_a_taken_key(alice, bob, &alices, bobs_key).await;
    ts.teardown().await;
}

/// What a card's body cites follows the body: a save that drops the key drops the
/// backlink, one that writes it again brings it back, the trash takes it and the restore
/// gives it back, and a body written by the editors together counts as any other.
#[tokio::test]
async fn backlinks_follow_the_body_through_saves_the_trash_and_editing_together() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = &ts.client;
    let items = imported(alice, ATTENTION, "bibtex").await;
    let item = items[0]["itemKey"].as_str().expect("key").to_owned();
    let board = open_board_with(&ts, &ts.client2).await;
    let card = card_citing(alice, &board, "[@vaswani2017attention]").await;
    let card_id = card["id"].as_str().expect("id").to_owned();
    assert_eq!(
        blocks_of(&backlinks(alice, &item).await),
        [card_id.as_str()]
    );

    let path = format!("{TEST_WS}/cards/{card_id}");
    let patched: Value = alice
        .patch(
            &path,
            &json!({"body": cites("no citation"), "readAt": card["updatedAt"]}),
        )
        .await
        .ok_json();
    assert!(
        backlinks(alice, &item).await.is_empty(),
        "the stale edge is gone"
    );
    let body = cites("again [@Vaswani2017Attention, p. 3]");
    alice
        .patch(
            &path,
            &json!({"body": body, "readAt": patched["updatedAt"]}),
        )
        .await
        .check_ok();
    assert_eq!(
        blocks_of(&backlinks(alice, &item).await),
        [card_id.as_str()]
    );

    alice
        .post(
            &format!("{TEST_WS}/boards/{board}/cards/batch-delete"),
            &json!({"cardIds": [card_id]}),
        )
        .await
        .check_no_content();
    assert!(
        backlinks(alice, &item).await.is_empty(),
        "a card in the trash cites nothing"
    );
    crate::blocks::restore_card(alice, &board, &card_id)
        .await
        .check_ok();
    assert_eq!(
        blocks_of(&backlinks(alice, &item).await),
        [card_id.as_str()]
    );

    let together = editing(&ts, &paragraphs(&["plain"])).await;
    let collab = together.app.collab().clone();
    let (editor, epoch) = joined(&collab, &together.app, &together.card_id, 7).await;
    let update = editor.append_paragraph("typed [@vaswani2017attention]");
    collab
        .take(
            &together.app,
            &together.card_id,
            epoch,
            &together.user1,
            &update,
        )
        .await
        .expect("taken");
    collab
        .write_body(&together.app, &together.card_id)
        .await
        .expect("written");
    let mut cited = blocks_of(&backlinks(alice, &item).await)
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    cited.sort();
    let mut expected = vec![card_id, together.card_id];
    expected.sort();
    assert_eq!(cited, expected);
    ts.teardown().await;
}

/// The rows of what a body cites go with its board to the trash and come back with it,
/// stay while the card alone is in the trash, and go when the trash is emptied.
#[tokio::test]
async fn citations_follow_the_board_to_the_trash_and_go_with_a_purge() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = &ts.client;
    let items = imported(alice, ATTENTION, "bibtex").await;
    let item = items[0]["itemKey"].as_str().expect("key").to_owned();
    let board = open_board_with(&ts, &ts.client2).await;
    let card = card_citing(alice, &board, "[@vaswani2017attention]").await;
    let card_id = card["id"].as_str().expect("id").to_owned();
    let (alice_id, org_id) = super::resolve_test_org_id(&ts).await;
    let store = ts.app.store().for_org(&org_id).expect("org store");
    let rows = async || store.count_rows("body_citations").await.expect("count");

    alice
        .delete(&format!("{TEST_WS}/containers/{board}"))
        .await
        .check_no_content();
    assert!(
        backlinks(alice, &item).await.is_empty(),
        "a board in the trash cites nothing"
    );
    assert_eq!(rows().await, 0, "its rows went with it");
    alice
        .post_empty(&format!("{TEST_WS}/containers/{board}/restore"))
        .await
        .check_ok();
    assert_eq!(
        blocks_of(&backlinks(alice, &item).await),
        [card_id.as_str()],
        "the board that came back cites again"
    );

    alice
        .post(
            &format!("{TEST_WS}/boards/{board}/cards/batch-delete"),
            &json!({"cardIds": [card_id]}),
        )
        .await
        .check_no_content();
    assert_eq!(
        rows().await,
        1,
        "the trash keeps the card's rows for a restore"
    );
    let listed: Value = alice
        .get(&format!("{TEST_WS}/library/items"))
        .await
        .ok_json();
    assert_eq!(
        listed["items"][0]["backlinkCount"], 0,
        "a card in the trash is not counted: {listed}"
    );
    // Only an administrator's Empty Trash takes the cards in it.
    ts.app
        .store()
        .execute_unchecked(&format!(
            "UPDATE workspace_members SET role = 'admin' WHERE user_id = '{alice_id}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'"
        ))
        .await
        .expect("Alice administers the test workspace");
    let emptied: Value = alice.delete(&format!("{TEST_WS}/trash")).await.ok_json();
    assert_eq!(emptied["purgedBlocks"], 1, "{emptied}");
    assert_eq!(rows().await, 0, "a purge takes them");
    assert!(
        backlinks(alice, &item).await.is_empty(),
        "nothing cites it any more"
    );
    ts.teardown().await;
}

/// The general purpose flags of each local header of `zip`, by the entry's name.
fn local_flags(zip: &[u8]) -> Vec<(String, u16)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = zip[at..].windows(4).position(|w| w == b"PK\x03\x04") {
        let start = at + offset;
        let flags = u16::from_le_bytes([zip[start + 6], zip[start + 7]]);
        let name_len = usize::from(u16::from_le_bytes([zip[start + 26], zip[start + 27]]));
        let name = &zip[start + 30..start + 30 + name_len];
        found.push((String::from_utf8_lossy(name).into_owned(), flags));
        at = start + 30 + name_len;
    }
    found
}

fn entry(zip: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).expect("a ZIP");
    let mut file = archive.by_name(name).expect(name);
    let mut text = String::new();
    file.read_to_string(&mut text).expect("UTF-8");
    text
}

/// The page of a bundle: its citations as `\cite`, the `%` commenting nothing out, and
/// nothing of its text TeX.
fn page_is_latex_of_its_own(page: &str) {
    assert!(
        page.contains("Accuracy rose 5\\% \\cite[p. 3]{kim2026costs} and R \\& D \\#2 x\\_1"),
        "{page}"
    );
    assert!(page.contains("\\cite{kim2026costs,missing1}"), "{page}");
    for command in ["\\input", "\\immediate", "\\write18", "\\markdown"] {
        assert!(!page.contains(command), "{command} in {page}");
    }
    assert!(
        page.contains("\\textbackslash{}input\\textbraceleft{}/etc/passwd"),
        "{page}"
    );
    assert!(!page.contains('\u{E000}'), "{page}");
}

fn header<'a>(response: &'a ApiResponse, name: &str) -> &'a str {
    response.headers[name].to_str().expect("a header")
}

/// What LaTeX reads as commands is escaped in BibTeX and kept in RIS; a page's
/// citations become `\cite` in a ZIP whose names are NFC and marked as UTF-8.
#[tokio::test]
async fn bibliographies_escape_and_the_overleaf_bundle_cites() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = &ts.client;
    let ris = "TY  - JOUR\nTI  - Costs of 100% & $5 {x}_y #1 \\input{/etc/passwd}\nAU  - Kim, Minsoo\nPY  - 2026\nT2  - Journal of A & B\nER  -\n";
    let made = imported(alice, ris, "ris").await;
    assert_eq!(made[0]["citekey"], "kim2026costs");

    let bib = alice
        .get(&format!("{TEST_WS}/library/export?format=bibtex"))
        .await;
    bib.check_ok();
    assert!(header(&bib, "content-type").starts_with("application/x-bibtex"));
    assert!(header(&bib, "content-disposition").starts_with("attachment"));
    assert_eq!(header(&bib, "x-content-type-options"), "nosniff");
    let text = bib.text();
    assert!(
        text.contains(
            "Costs of 100\\% \\& \\$5 \\textbraceleft{}x\\textbraceright{}\\_y \\#1 \\textbackslash{}input\\textbraceleft{}/etc/passwd\\textbraceright{}"
        ),
        "{text}"
    );
    assert!(!text.contains("\\input{"), "{text}");
    let ris_out = alice
        .get(&format!("{TEST_WS}/library/export?format=ris"))
        .await;
    assert!(
        ris_out
            .text()
            .contains("TI  - Costs of 100% & $5 {x}_y #1 \\input{/etc/passwd}\r\n")
    );
    let refused = alice
        .get(&format!("{TEST_WS}/library/export?format=xml"))
        .await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    let wiki: Value = alice
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Lab", "visibility": "open"}),
        )
        .await
        .created_json();
    let wiki = wiki["id"].as_str().expect("id").to_owned();
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let page: Value = alice
        .post(&pages, &json!({"title": "연구 노트"}))
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("id").to_owned();
    let body = cites(
        "Accuracy rose 5% [@kim2026costs, p. 3] and R & D #2 x_1^2 ~$3 {a} \\input{/etc/passwd} \
         \\immediate\\write18{rm -rf ~} [@kim2026costs; @missing1].",
    );
    alice
        .patch(
            &format!("{pages}/{page_id}"),
            &json!({"body": body, "readAt": page["updatedAt"]}),
        )
        .await
        .check_ok();
    let bundle = alice
        .get(&format!(
            "{TEST_WS}/containers/{wiki}/blocks/{page_id}/overleaf"
        ))
        .await;
    bundle.check_ok();
    assert_eq!(header(&bundle, "content-type"), "application/zip");
    assert!(header(&bundle, "content-disposition").contains("filename*=UTF-8''"));
    let flags = local_flags(&bundle.body);
    assert_eq!(flags.len(), 3, "{flags:?}");
    for (name, flag) in &flags {
        assert!(name.starts_with("연구 노트/"), "{name}");
        assert_ne!(flag & 0x0800, 0, "{name} is marked as UTF-8");
    }
    page_is_latex_of_its_own(&entry(&bundle.body, "연구 노트/page.tex"));
    let main = entry(&bundle.body, "연구 노트/main.tex");
    assert!(main.contains("\\bibliography{references}"), "{main}");
    assert!(
        main.contains("\\input{page}") && !main.contains("markdown"),
        "{main}"
    );
    let references = entry(&bundle.body, "연구 노트/references.bib");
    assert!(
        references.contains("@article{kim2026costs,"),
        "{references}"
    );
    assert!(
        references.contains("% Cited with no entry here: missing1"),
        "{references}"
    );

    ts.teardown().await;
}

/// A body that cites more keys than are looked up (the first 200) has those past the
/// bound listed at the head of the Overleaf bundle's `references.bib`, as a key that
/// names nothing is.
#[tokio::test]
async fn keys_past_those_looked_up_are_listed_in_the_overleaf_bundle() {
    let ts = Setup::native().start().await.init_basic().await;
    let alice = &ts.client;
    let wiki: Value = alice
        .post(
            &format!("{TEST_WS}/wikis"),
            &json!({"title": "Lab", "visibility": "open"}),
        )
        .await
        .created_json();
    let wiki = wiki["id"].as_str().expect("id").to_owned();
    let pages = format!("{TEST_WS}/wikis/{wiki}/pages");
    let page: Value = alice
        .post(&pages, &json!({"title": "Many"}))
        .await
        .created_json();
    let page_id = page["id"].as_str().expect("id").to_owned();
    let keys: Vec<String> = (0..203).map(|at| format!("@many{at}")).collect();
    let groups: Vec<String> = keys
        .chunks(10)
        .map(|group| format!("[{}]", group.join("; ")))
        .collect();
    let many = cites(&format!("All of {}.", groups.join(" ")));
    alice
        .patch(
            &format!("{pages}/{page_id}"),
            &json!({"body": many, "readAt": page["updatedAt"]}),
        )
        .await
        .check_ok();
    let bundle = alice
        .get(&format!(
            "{TEST_WS}/containers/{wiki}/blocks/{page_id}/overleaf"
        ))
        .await;
    bundle.check_ok();
    let references = entry(&bundle.body, "Many/references.bib");
    assert!(
        references.contains(
            "% Cited past the first 200 keys, which are all looked up, so with no entry here: \
             many200, many201, many202"
        ),
        "{references}"
    );
    ts.teardown().await;
}

/// A diary entry that writes `[@key]` cites nothing anyone can follow: no row is kept.
#[tokio::test]
async fn a_diary_entry_cites_nothing() {
    let ts = Setup::native().start().await.init_basic().await;
    let own = crate::own_space::own_workspace(&ts.client).await;
    let ws = format!("/w/{}", own.id);
    let diary = crate::diaries::a_diary(&ts.client, &ws).await;
    let entry = crate::diaries::written(&ts.client, &diary, &json!({"date": "2024-03-01"})).await;
    let entry_path = format!("{diary}/entries/{}", entry["id"].as_str().expect("id"));
    crate::diaries::write_body(
        &ts.client,
        &entry_path,
        &entry,
        "secret [@vaswani2017attention]",
    )
    .await;
    let store = ts.app.store().for_org(&own.org_id).expect("org store");
    assert_eq!(store.count_rows("body_citations").await.expect("count"), 0);
    ts.teardown().await;
}

/// The MCP tools answer as the routes do, for the token's user.
#[tokio::test]
async fn the_mcp_tools_resolve_and_export_for_their_user() {
    let ts = Setup::native().start().await.init_basic().await;
    let alices = imported(&ts.client, ATTENTION, "bibtex").await[0]["itemKey"].clone();
    let mine = agent_of(&ts, &ts.client, "read", &[TEST_WORKSPACE_ID]).await;
    let theirs = agent_of(&ts, &ts.client2, "read", &[TEST_WORKSPACE_ID]).await;
    let ask = json!({"workspaceId": TEST_WORKSPACE_ID, "keys": ["vaswani2017attention"]});
    let named = called(&mine, "paper_resolve_citations", &ask).await;
    assert_eq!(
        named["citations"][0]["item"]["title"],
        "Attention Is All You Need"
    );
    let unnamed = called(&theirs, "paper_resolve_citations", &ask).await;
    assert_eq!(unnamed["citations"][0]["item"], Value::Null);
    let export = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex", "keys": ["vaswani2017attention"]});
    let written = called(&mine, "paper_export_bibliography", &export).await;
    assert_eq!(written["count"], 1);
    assert!(
        written["text"]
            .as_str()
            .expect("text")
            .contains("{vaswani2017attention,")
    );
    assert_eq!(
        (written["total"].clone(), written["truncated"].clone()),
        (json!(1), json!(false))
    );
    let nothing = called(&theirs, "paper_export_bibliography", &export).await;
    assert_eq!(
        (nothing["count"].clone(), nothing["text"].clone()),
        (json!(0), json!(""))
    );
    assert_eq!(written["shadowed"], json!([]));

    // Once a paper shared in the workspace has the key of Bob's own, he is told so.
    imported(&ts.client2, ATTENTION, "bibtex").await;
    ts.client
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": alices}], "visibility": "workspace"}),
        )
        .await
        .check_ok();
    let shared = called(&theirs, "paper_export_bibliography", &export).await;
    assert_eq!(
        (&shared["count"], &shared["shadowed"]),
        (
            &json!(1),
            &json!([{"key": "vaswani2017attention", "yours": "Attention Is All You Need"}])
        ),
        "{shared}"
    );
    // An untitled paper of his is named by its item key, as its line of the `.bib` is.
    let graphs = "@article{lee2020graphs,\n  title = {Graphs},\n  year = {2020}\n}\n";
    let shared_graphs = imported(&ts.client, graphs, "bibtex").await[0]["itemKey"].clone();
    let untitled = "@article{lee2020graphs,\n  year = {2020}\n}\n";
    let bobs = imported(&ts.client2, untitled, "bibtex").await[0]["itemKey"].clone();
    ts.client
        .post(
            &format!("{TEST_WS}/library/visibility"),
            &json!({"items": [{"libraryId": "users/1", "itemKey": shared_graphs}], "visibility": "workspace"}),
        )
        .await
        .check_ok();
    let keyed =
        json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex", "keys": ["lee2020graphs"]});
    let told = called(&theirs, "paper_export_bibliography", &keyed).await;
    assert_eq!(
        told["shadowed"],
        json!([{"key": "lee2020graphs", "yours": bobs}]),
        "{told}"
    );

    // A library past 64 KiB of text is cut after its last whole entry, and says so.
    let long_title = "Attention ".repeat(190);
    let many = (0..40)
        .map(|at| {
            format!("@article{{long{at},\n  title = {{{long_title}{at}}},\n  year = {{2020}}\n}}\n")
        })
        .collect::<Vec<_>>()
        .concat();
    imported(&ts.client, &many, "bibtex").await;
    let all = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex"});
    let cut = called(&mine, "paper_export_bibliography", &all).await;
    let text = cut["text"].as_str().expect("text");
    assert!(text.len() <= 64 * 1024, "{}", text.len());
    assert_eq!(cut["truncated"], true);
    // The forty, the one imported first and the shadowed key's titled paper.
    assert_eq!(cut["total"], 42);
    let count = cut["count"].as_u64().expect("count");
    assert!((1..42).contains(&count), "{count}");
    assert_eq!(
        text.matches("\n}\n\n").count(),
        usize::try_from(count).expect("fits")
    );
    assert!(text.ends_with("\n}\n\n"), "whole entries only");
    ts.teardown().await;
}

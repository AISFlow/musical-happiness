//! Inline `[@citekey]` citations (Wave 28A): what a key names for each reader and never
//! for another, the backlinks a body's citations make and unmake as it is written, put in
//! the trash and brought back, `.bib`/`.ris` downloads, the Overleaf bundle, and the MCP
//! tools.

use std::io::{Cursor, Read as _};

use fvoci_model::{ContainerMember, ContainerRole, ContainerVisibility};
use reqwest::Method;
use serde_json::{Value, json};

use crate::collab::{editing, joined, paragraphs};
use crate::common::{ApiResponse, Client, Setup, TEST_WORKSPACE_ID, TEST_WS, TestServer};
use crate::mcp::{agent_of, called};
use crate::steps::Steps;

/// The key that [`ATTENTION`] is imported under.
const KEY: &str = "vaswani2017attention";

/// Writes the body `{body}` of the card `{card}` as it was read at `{read}`, and names
/// when it was written `{read}`.
const SAVED: &str =
    r#"PATCH {ws}/cards/{card} {"body": {body}, "readAt": {read}} => 200 | read=/updatedAt"#;

/// Puts the card `{card}` of the board `{board}` in the trash.
const TRASHED: &str =
    r#"POST {ws}/boards/{board}/cards/batch-delete {"cardIds": ["{card}"]} => 204"#;

/// Imports `text` (BibTeX or RIS) into `client`'s library: the items made.
async fn imported(client: &Client, text: &str, format: &str) -> Vec<Value> {
    let path = format!("{TEST_WS}/library/import/bibliography?format={format}");
    let import = client.request(Method::POST, &path);
    let import = import.header("Content-Type", "text/plain");
    let answer: Value = Client::send(import.body(text.to_owned())).await.ok_json();
    answer["items"].as_array().expect("items").clone()
}

fn cites(text: &str) -> Value {
    json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": text}]}
    ]})
}

/// A card made by `client` on `board` with a body of `text`: its identifier.
async fn card_citing(client: &Client, board: &str, text: &str) -> Value {
    let card = json!({"title": "Notes", "body": cites(text)});
    let cards = format!("{TEST_WS}/boards/{board}/cards");
    client.post(&cards, &card).await.created_json()
}

async fn resolved(client: &Client, keys: &str) -> Value {
    let keys = format!("{TEST_WS}/library/citekeys?keys={keys}");
    client.get(&keys).await.ok_json()
}

/// The items of `client`'s library, as its list has them.
async fn library_of(client: &Client) -> Value {
    let items = format!("{TEST_WS}/library/items");
    client.get(&items).await.ok_json()
}

/// What `client` is answered sharing `item_key` of their library with the workspace.
async fn share(client: &Client, item_key: impl serde::Serialize) -> ApiResponse {
    let shared = json!({
        "items": [{"libraryId": "users/1", "itemKey": item_key}], "visibility": "workspace",
    });
    let visibility = format!("{TEST_WS}/library/visibility");
    client.post(&visibility, &shared).await
}

/// The backlinks `client` reads of their item `key`.
async fn backlinks(client: &Client, item_key: &str) -> Vec<Value> {
    let item = format!("{TEST_WS}/library/items/{item_key}");
    let detail: Value = client.get(&item).await.ok_json();
    detail["backlinks"].as_array().expect("backlinks").clone()
}

fn blocks_of(links: &[Value]) -> Vec<&str> {
    let blocks = links.iter().map(|link| link["blockId"].as_str());
    blocks.map(|block| block.expect("a block")).collect()
}

/// The blocks that cite `client`'s item `item_key`, as its backlinks say.
async fn cited_by(client: &Client, item_key: &str) -> Vec<String> {
    let links = backlinks(client, item_key).await;
    blocks_of(&links).into_iter().map(str::to_owned).collect()
}

/// Cited by a citation attached to `card_id` too, the card is one backlink of `item_key`,
/// as the paper's detail lists it.
async fn cited_by_an_attached_citation_too(client: &Client, card_id: &str, item_key: &str) {
    let citation = json!({"itemKey": item_key, "page": 2});
    let citations = format!("{TEST_WS}/cards/{card_id}/citations");
    client.post(&citations, &citation).await.check_created();
    let links = backlinks(client, item_key).await;
    assert_eq!(links.len(), 1, "one backlink of the card");
    let listed = library_of(client).await;
    assert_eq!(listed["items"][0]["backlinkCount"], 1, "{listed}");
}

/// `sharer`'s `item_key`, whose key `vaswani2017attention` `reader`'s `theirs` has shared
/// already, is shared under the next key and says so: `[@vaswani2017attention]` goes on
/// naming `theirs` for everyone.
async fn shared_under_a_taken_key(reader: &Client, sharer: &Client, theirs: &str, item_key: &str) {
    let answer: Value = share(sharer, item_key).await.ok_json();
    let rekeyed = json!([{"libraryId": "users/1", "itemKey": item_key,
        "from": "vaswani2017attention", "to": "vaswani2017attention-b"}]);
    assert_eq!(answer["rekeyed"], rekeyed, "{answer}");
    for client in [reader, sharer] {
        let after = resolved(client, KEY).await;
        let citation = &after["citations"][0];
        assert_eq!(citation["item"]["itemKey"], json!(theirs), "{after}");
        // Neither has a private item of the key now: neither is told of one.
        assert!(citation.get("shadowedOwn").is_none(), "{after}");
    }
}

async fn open_board_with(ts: &TestServer, editor: &Client) -> String {
    let open = ContainerVisibility::Open;
    let board = ts.create_board(TEST_WORKSPACE_ID, open).await;
    let editor = editor.me().await.id;
    let member = ContainerMember::new(&board.id, editor, ContainerRole::Editor);
    let added = ts.client.add_member_in(TEST_WORKSPACE_ID, &member).await;
    added.check_ok();
    board.id
}

/// The first user's import of [`ATTENTION`], a card of theirs that cites it on a board
/// the second user edits too, and the steps of the server about them: `{board}` and
/// `{card}`, which was read at `{read}`. With the steps, the item and the card.
async fn cited_card(ts: &TestServer) -> (Steps, String, String) {
    let alice = &ts.client;
    let items = imported(alice, ATTENTION, "bibtex").await;
    let item = items[0]["itemKey"].as_str().expect("key").to_owned();
    let board = open_board_with(ts, &ts.client2).await;
    let card = card_citing(alice, &board, "[@vaswani2017attention]").await;
    let card_id = card["id"].as_str().expect("id").to_owned();
    let mut steps = Steps::of(ts);
    steps.name("board", board);
    steps.name("card", &card_id);
    steps.name("read", card["updatedAt"].to_string());
    (steps, item, card_id)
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
    assert_eq!(items[0]["citekey"], KEY, "a key given is kept");
    let alices = items[0]["itemKey"].as_str().expect("key").to_owned();
    let board = open_board_with(&ts, bob).await;
    let text = "As shown [@vaswani2017attention; @nobody2020].";
    let card = card_citing(bob, &board, text).await;
    let card_id = card["id"].as_str().expect("id");

    let for_bob = resolved(bob, "vaswani2017attention,nobody2020").await;
    let nothing = json!({"citations": [
        {"key": "vaswani2017attention", "item": null},
        {"key": "nobody2020", "item": null}
    ]});
    assert_eq!(for_bob, nothing);
    let for_alice = resolved(alice, "VASWANI2017attention").await;
    let named = &for_alice["citations"][0]["item"];
    assert_eq!(named["itemKey"], json!(alices));
    assert_eq!(named["title"], "Attention Is All You Need");
    let links = backlinks(alice, &alices).await;
    assert_eq!(blocks_of(&links), [card_id], "Bob's card cites it for her");
    assert_eq!(links[0]["inline"], true);
    let listed = library_of(alice).await;
    assert_eq!(listed["items"][0]["backlinkCount"], 1, "{listed}");
    cited_by_an_attached_citation_too(alice, card_id, &alices).await;

    let bibliography = format!("{TEST_WS}/containers/{board}/blocks/{card_id}/bibliography");
    let bib = bob.get(&format!("{bibliography}?format=bibtex")).await;
    bib.check_ok();
    assert!(!bib.text().contains("Attention"), "{}", bib.text());
    let bobs = imported(bob, ATTENTION, "bibtex").await;
    assert_eq!(bobs[0]["citekey"], KEY, "her private key takes nothing");

    let answer: Value = share(alice, &alices).await.ok_json();
    assert_eq!(answer["rekeyed"], json!([]), "no other is shared under it");
    let shared = resolved(bob, KEY).await;
    // Both items have the key; Bob's own is private, Alice's is the workspace's.
    let first = &shared["citations"][0];
    let theirs = &first["item"];
    assert_eq!(theirs["isOwner"], false, "shared first: {shared}");
    assert_eq!(theirs["visibility"], "workspace", "shared first: {shared}");
    // Bob is told that what he cited of his own now names the shared paper.
    let own = &first["shadowedOwn"]["itemKey"];
    assert_eq!(own, &bobs[0]["itemKey"], "{shared}");
    // BibTeX is what a bibliography is written in when no format is asked for.
    let bib = bob.get(&bibliography).await;
    let text = bib.text();
    assert!(text.contains("@misc{vaswani2017attention,"), "{text}");
    // And told in the file he exports, which no one else reads.
    let told = "% The key vaswani2017attention names the paper shared in this workspace; your \
                own \u{201c}Attention Is All You Need\u{201d} has it too.";
    assert!(text.contains(told), "{text}");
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
    let (mut steps, item, card_id) = cited_card(&ts).await;
    assert_eq!(cited_by(alice, &item).await, [card_id.as_str()]);

    steps.name("body", cites("no citation").to_string());
    steps.run(SAVED).await.json::<Value>();
    let links = backlinks(alice, &item).await;
    assert!(links.is_empty(), "the stale edge is gone");
    let body = cites("again [@Vaswani2017Attention, p. 3]");
    steps.name("body", body.to_string());
    steps.run(SAVED).await;
    assert_eq!(cited_by(alice, &item).await, [card_id.as_str()]);

    steps.run(TRASHED).await;
    let links = backlinks(alice, &item).await;
    assert!(links.is_empty(), "a card in the trash cites nothing");
    let board = steps.named("board");
    let restored = crate::blocks::restore_card(alice, board, &card_id).await;
    restored.check_ok();
    assert_eq!(cited_by(alice, &item).await, [card_id.as_str()]);

    let together = editing(&ts, &paragraphs(&["plain"])).await;
    let collab = together.app.collab().clone();
    let (app, typed) = (&together.app, &together.card_id);
    let (editor, epoch) = joined(&collab, app, typed, 7).await;
    let update = editor.append_paragraph("typed [@vaswani2017attention]");
    let taken = collab.take(app, typed, epoch, &together.user1, &update);
    taken.await.expect("taken");
    collab.write_body(app, typed).await.expect("written");
    let mut cited = cited_by(alice, &item).await;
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
    let (mut steps, item, card_id) = cited_card(&ts).await;
    let (alice_id, org_id) = super::resolve_test_org_id(&ts).await;
    let store = ts.app.store().for_org(&org_id).expect("org store");
    let rows = async || store.count_rows("body_citations").await.expect("count");

    steps.run("DELETE {ws}/containers/{board} => 204").await;
    let links = backlinks(alice, &item).await;
    assert!(links.is_empty(), "a board in the trash cites nothing");
    assert_eq!(rows().await, 0, "its rows went with it");
    let restored = "POST {ws}/containers/{board}/restore => 200";
    steps.run(restored).await;
    let (cited, again) = (cited_by(alice, &item).await, [card_id.as_str()]);
    assert_eq!(cited, again, "the board that came back cites again");

    steps.run(TRASHED).await;
    let kept = rows().await;
    assert_eq!(kept, 1, "the trash keeps the card's rows for a restore");
    let listed = library_of(alice).await;
    let counted = &listed["items"][0]["backlinkCount"];
    assert_eq!(counted, 0, "a card in the trash is not counted: {listed}");
    // Only an administrator's Empty Trash takes the cards in it.
    let promoted = format!(
        "UPDATE workspace_members SET role = 'admin' WHERE user_id = '{alice_id}' \
         AND workspace_id = '{TEST_WORKSPACE_ID}'"
    );
    let promoted = ts.app.store().execute_unchecked(&promoted).await;
    promoted.expect("Alice administers the test workspace");
    let emptied: Value = steps.run("DELETE {ws}/trash => 200").await.json();
    assert_eq!(emptied["purgedBlocks"], 1, "{emptied}");
    assert_eq!(rows().await, 0, "a purge takes them");
    let links = backlinks(alice, &item).await;
    assert!(links.is_empty(), "nothing cites it any more");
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
    let cited = "Accuracy rose 5\\% \\cite[p. 3]{kim2026costs} and R \\& D \\#2 x\\_1";
    assert!(page.contains(cited), "{page}");
    assert!(page.contains("\\cite{kim2026costs,missing1}"), "{page}");
    for command in ["\\input", "\\immediate", "\\write18", "\\markdown"] {
        assert!(!page.contains(command), "{command} in {page}");
    }
    let escaped = "\\textbackslash{}input\\textbraceleft{}/etc/passwd";
    assert!(page.contains(escaped), "{page}");
    assert!(!page.contains('\u{E000}'), "{page}");
}

fn header<'a>(response: &'a ApiResponse, name: &str) -> &'a str {
    response.headers[name].to_str().expect("a header")
}

/// The Overleaf bundle of `{page}`, a page called `title` of `{wiki}`, an open wiki made
/// for it, once its body cites `text`.
async fn bundle_of(steps: &mut Steps, title: &str, text: &str) -> ApiResponse {
    steps.name("title", title);
    steps.name("body", cites(text).to_string());
    let bundle = r#"
POST {ws}/wikis {"title": "Lab", "visibility": "open"} => 201 | wiki=/id
POST {ws}/wikis/{wiki}/pages {"title": "{title}"} => 201 | page=/id | read=/updatedAt
PATCH {ws}/wikis/{wiki}/pages/{page} {"body": {body}, "readAt": {read}} => 200
GET {ws}/containers/{wiki}/blocks/{page}/overleaf => 200"#;
    steps.run(bundle).await
}

/// What LaTeX reads as commands is escaped in BibTeX and kept in RIS; a page's
/// citations become `\cite` in a ZIP whose names are NFC and marked as UTF-8.
#[tokio::test]
async fn bibliographies_escape_and_the_overleaf_bundle_cites() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let ris = "TY  - JOUR\nTI  - Costs of 100% & $5 {x}_y #1 \\input{/etc/passwd}\nAU  - Kim, Minsoo\nPY  - 2026\nT2  - Journal of A & B\nER  -\n";
    let made = imported(&ts.client, ris, "ris").await;
    assert_eq!(made[0]["citekey"], "kim2026costs");

    let bib = "GET {ws}/library/export?format=bibtex => 200";
    let bib = steps.run(bib).await;
    assert!(header(&bib, "content-type").starts_with("application/x-bibtex"));
    assert!(header(&bib, "content-disposition").starts_with("attachment"));
    assert_eq!(header(&bib, "x-content-type-options"), "nosniff");
    let text = bib.text();
    let escaped = "Costs of 100\\% \\& \\$5 \\textbraceleft{}x\\textbraceright{}\\_y \\#1 \\textbackslash{}input\\textbraceleft{}/etc/passwd\\textbraceright{}";
    assert!(text.contains(escaped), "{text}");
    assert!(!text.contains("\\input{"), "{text}");
    let ris_out = steps.ask("GET {ws}/library/export?format=ris").await;
    let kept = "TI  - Costs of 100% & $5 {x}_y #1 \\input{/etc/passwd}\r\n";
    assert!(ris_out.text().contains(kept));
    steps.run("GET {ws}/library/export?format=xml => 400").await;

    let body = "Accuracy rose 5% [@kim2026costs, p. 3] and R & D #2 x_1^2 ~$3 {a} \
                \\input{/etc/passwd} \\immediate\\write18{rm -rf ~} [@kim2026costs; @missing1].";
    let bundle = bundle_of(&mut steps, "연구 노트", body).await;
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
    let inputs = main.contains("\\input{page}") && !main.contains("markdown");
    assert!(inputs, "{main}");
    let references = entry(&bundle.body, "연구 노트/references.bib");
    let has = |text: &str| references.contains(text);
    assert!(has("@article{kim2026costs,"), "{references}");
    assert!(has("% Cited with no entry here: missing1"), "{references}");

    ts.teardown().await;
}

/// A body that cites more keys than are looked up (the first 200) has those past the
/// bound listed at the head of the Overleaf bundle's `references.bib`, as a key that
/// names nothing is.
#[tokio::test]
async fn keys_past_those_looked_up_are_listed_in_the_overleaf_bundle() {
    let ts = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&ts);
    let keys: Vec<String> = (0..203).map(|at| format!("@many{at}")).collect();
    let group = |group: &[String]| format!("[{}]", group.join("; "));
    let groups: Vec<String> = keys.chunks(10).map(group).collect();
    let many = format!("All of {}.", groups.join(" "));
    let bundle = bundle_of(&mut steps, "Many", &many).await;
    let references = entry(&bundle.body, "Many/references.bib");
    let past = "% Cited past the first 200 keys, which are all looked up, so with no entry here: \
                many200, many201, many202";
    assert!(references.contains(past), "{references}");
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
    let text = "secret [@vaswani2017attention]";
    crate::diaries::write_body(&ts.client, &entry_path, &entry, text).await;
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
    let title = &named["citations"][0]["item"]["title"];
    assert_eq!(title, "Attention Is All You Need");
    let unnamed = called(&theirs, "paper_resolve_citations", &ask).await;
    assert_eq!(unnamed["citations"][0]["item"], Value::Null);
    let export = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex", "keys": ["vaswani2017attention"]});
    let exported = "paper_export_bibliography";
    let written = called(&mine, exported, &export).await;
    assert_eq!(written["count"], 1);
    let text = written["text"].as_str().expect("text");
    assert!(text.contains("{vaswani2017attention,"));
    assert_eq!(written["total"], json!(1));
    assert_eq!(written["truncated"], json!(false));
    let nothing = called(&theirs, exported, &export).await;
    assert_eq!(nothing["count"], json!(0));
    assert_eq!(nothing["text"], json!(""));
    assert_eq!(written["shadowed"], json!([]));

    // Once a paper shared in the workspace has the key of Bob's own, he is told so.
    imported(&ts.client2, ATTENTION, "bibtex").await;
    share(&ts.client, &alices).await.check_ok();
    let shared = called(&theirs, exported, &export).await;
    assert_eq!(shared["count"], json!(1), "{shared}");
    let yours = json!([{"key": "vaswani2017attention", "yours": "Attention Is All You Need"}]);
    assert_eq!(shared["shadowed"], yours, "{shared}");
    // An untitled paper of his is named by its item key, as its line of the `.bib` is.
    let graphs = "@article{lee2020graphs,\n  title = {Graphs},\n  year = {2020}\n}\n";
    let shared_graphs = imported(&ts.client, graphs, "bibtex").await[0]["itemKey"].clone();
    let untitled = "@article{lee2020graphs,\n  year = {2020}\n}\n";
    let bobs = imported(&ts.client2, untitled, "bibtex").await[0]["itemKey"].clone();
    share(&ts.client, &shared_graphs).await.check_ok();
    let keyed =
        json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex", "keys": ["lee2020graphs"]});
    let told = called(&theirs, exported, &keyed).await;
    let yours = json!([{"key": "lee2020graphs", "yours": bobs}]);
    assert_eq!(told["shadowed"], yours, "{told}");

    // A library past 64 KiB of text is cut after its last whole entry, and says so.
    let long_title = "Attention ".repeat(190);
    let one = |at: i32| {
        format!("@article{{long{at},\n  title = {{{long_title}{at}}},\n  year = {{2020}}\n}}\n")
    };
    let many = (0..40).map(one).collect::<Vec<_>>().concat();
    imported(&ts.client, &many, "bibtex").await;
    let all = json!({"workspaceId": TEST_WORKSPACE_ID, "format": "bibtex"});
    let cut = called(&mine, exported, &all).await;
    let text = cut["text"].as_str().expect("text");
    assert!(text.len() <= 64 * 1024, "{}", text.len());
    assert_eq!(cut["truncated"], true);
    // The forty, the one imported first and the shadowed key's titled paper.
    assert_eq!(cut["total"], 42);
    let count = cut["count"].as_u64().expect("count");
    assert!((1..42).contains(&count), "{count}");
    let whole = text.matches("\n}\n\n").count();
    assert_eq!(whole, usize::try_from(count).expect("fits"));
    assert!(text.ends_with("\n}\n\n"), "whole entries only");
    ts.teardown().await;
}

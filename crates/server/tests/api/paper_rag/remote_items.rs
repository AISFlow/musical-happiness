//! The item a paper fetched by its DOI or arXiv identifier is written as (Codex on
//! `a20b93673`): one work is one item, whichever of its names it is given by; two
//! ingests of one work at once never move its item from one workspace to another; and
//! an item that only shares the key of a paper's identifier is not taken for it.

use fvoci_model::dav::library_item::{LibraryVisibility, UpsertLibraryItem, ZoteroLibraryId};
use fvoci_model::paper::deterministic_item_key;
use fvoci_server::app::PaperRemoteOverride;
use fvoci_server::egress::Addresses;
use reqwest::StatusCode;
use serde_json::{Value, json};

use super::fixtures::{build_unicode_pdf, start_mock_paper_remote};
use super::resolve_test_org_id;
use crate::common::{ApiResponse, ROOT_WORKSPACE_ID, ROOT_WS, Setup, TEST_WS, TestServer};

/// A server whose fetches of papers go to the mock, with its handle to stop it.
async fn with_mock_remote() -> (TestServer, tokio::task::JoinHandle<()>) {
    let ts = Setup::native().start().await.init_basic().await;
    let (mock_base, _hits, mock) = start_mock_paper_remote(build_unicode_pdf(&["본문"])).await;
    ts.app.set_paper_remote_override(Some(PaperRemoteOverride {
        crossref_base: mock_base.clone(),
        arxiv_api_base: mock_base.clone(),
        arxiv_pdf_base: mock_base,
        allowed_hosts: vec!["127.0.0.1".to_owned()],
        addresses: Addresses::Any,
    }));
    (ts, mock)
}

/// Ingests `identifier` into the workspace at `ws`, shared there.
async fn ingest(ts: &TestServer, ws: &str, identifier: &str) -> ApiResponse {
    let body = json!({"identifier": identifier, "visibility": "workspace"});
    ts.client
        .post(&format!("{ws}/library/ingest/identifier"), &body)
        .await
}

/// The item of a 201 of an ingest.
fn item_of(response: &ApiResponse, what: &str) -> Value {
    assert_eq!(
        response.status,
        StatusCode::CREATED,
        "{what}: {}",
        response.text()
    );
    response.created_json::<Value>()["item"].clone()
}

/// A paper ingested by the DOI arXiv gave it and then by its arXiv identifier, or the
/// other way, is one item: the same key in the workspace, refused (409) in another, and
/// arXiv's DOI recorded on it. Before, the arXiv DOI went to Crossref, whose real answer
/// is 404, and where the mock answered it, the two names made two items.
#[tokio::test]
async fn a_paper_given_by_its_arxiv_doi_and_by_its_arxiv_id_is_one_item() {
    let (ts, mock) = with_mock_remote().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    for (first, second, doi) in [
        (
            "https://doi.org/10.48550/arXiv.2401.12345",
            "arXiv:2401.12345",
            "10.48550/arXiv.2401.12345",
        ),
        (
            "arXiv:2402.00002",
            "10.48550/arXiv.2402.00002",
            "10.48550/arXiv.2402.00002",
        ),
    ] {
        let one = item_of(&ingest(&ts, TEST_WS, first).await, first);
        let again = item_of(&ingest(&ts, TEST_WS, second).await, second);
        assert_eq!(again["itemKey"], one["itemKey"], "{first} then {second}");
        assert_eq!(again["doi"], doi, "{first} then {second}: {again}");
        for name in [first, second] {
            let elsewhere = ingest(&ts, ROOT_WS, name).await;
            assert_eq!(
                elsewhere.status,
                StatusCode::CONFLICT,
                "{name}: {}",
                elsewhere.text()
            );
        }
    }
    let org = ts.app.store().for_org(&org_id).expect("the organization");
    let items = org
        .list_library_items_by_owner(&alice_id)
        .await
        .expect("the items");
    assert_eq!(items.len(), 2, "{items:?}");
    mock.abort();
    ts.teardown().await;
}

/// Two ingests of one work at once, into two workspaces: the one paused after it looked
/// for the item goes on once the other has shared the item, and is refused (409), the
/// item staying where the other put it, whichever workspace goes first. A file the
/// refused ingest published is taken back. Before, it wrote the item over into its own
/// workspace.
#[tokio::test]
async fn of_two_ingests_of_one_work_at_once_the_second_does_not_move_its_item() {
    let (ts, mock) = with_mock_remote().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    // The DOI has no file; the arXiv paper has one.
    for (identifier, paused, first) in [
        ("10.1000/reingest-vis", TEST_WS, ROOT_WS),
        ("arXiv:2401.12345", ROOT_WS, TEST_WS),
    ] {
        let paused_id = paused.trim_start_matches("/w/");
        let (waiting, go) = ts.app.pause_paper_ingest(paused_id);
        let late = ingest(&ts, paused, identifier);
        let early = async {
            waiting.notified().await;
            let early = ingest(&ts, first, identifier).await;
            go.notify_one();
            early
        };
        let (late, early) = tokio::join!(late, early);
        let shared = item_of(&early, identifier);
        assert_eq!(
            late.status,
            StatusCode::CONFLICT,
            "{identifier}: {}",
            late.text()
        );
        let key = shared["itemKey"].as_str().expect("a key");
        let seen: Value = ts
            .client
            .get(&format!("{first}/library/items/{key}"))
            .await
            .ok_json();
        assert_eq!(
            seen["item"]["visibility"], "workspace",
            "{identifier}: {seen}"
        );
        assert_eq!(
            seen["item"]["workspaceId"],
            first.trim_start_matches("/w/"),
            "{identifier}: {seen}"
        );
    }
    // The refused arXiv ingest published its file into the root workspace first.
    let org = ts.app.store().for_org(&org_id).expect("the organization");
    let root = org
        .ensure_workspace_root(ROOT_WORKSPACE_ID, &alice_id)
        .await
        .expect("a root");
    let folder = org
        .resolve_dav_path(&root.id, &["Shared Library"])
        .await
        .expect("the path")
        .target
        .expect("the folder the refused ingest made");
    let files = org
        .list_dav_children_page(&folder.id, None, 10)
        .await
        .expect("the files");
    assert!(files.is_empty(), "{files:?}");
    mock.abort();
    ts.teardown().await;
}

/// The key of a paper's identifier names its item only in `users/1`, and only an item
/// with no DOI, whose DOI it then records. An item there with another DOI is another
/// work, and one in a Zotero group library another library's: both keep what they are,
/// and the paper is given the next key from its identifier. Before, the item at the key
/// was written over, in whichever library it was.
#[tokio::test]
async fn an_item_that_only_shares_the_key_of_a_papers_identifier_is_not_taken_for_it() {
    let (ts, mock) = with_mock_remote().await;
    let (alice_id, org_id) = resolve_test_org_id(&ts).await;
    let org = ts.app.store().for_org(&org_id).expect("the organization");
    let taken = deterministic_item_key("doi:10.1000/reingest-vis");
    let another = |library_id, visibility, title: &str| UpsertLibraryItem {
        owner_id: alice_id.clone(),
        library_id,
        item_key: taken.clone(),
        visibility,
        title: Some(title.to_owned()),
        authors: None,
        year: None,
        doi: Some("10.1000/another-work".to_owned()),
        venue: None,
        citekey: None,
        dav_node_id: None,
    };
    let mine = org
        .upsert_library_item(&another(
            ZoteroLibraryId::User(1),
            LibraryVisibility::Owner,
            "Another work",
        ))
        .await
        .expect("a synced item");
    let group = org
        .upsert_library_item(&another(
            ZoteroLibraryId::Group(7),
            LibraryVisibility::Workspace(ROOT_WORKSPACE_ID.to_owned()),
            "A group's work",
        ))
        .await
        .expect("a group's item");
    let item = item_of(
        &ingest(&ts, TEST_WS, "10.1000/reingest-vis").await,
        "the DOI",
    );
    assert_ne!(item["itemKey"], taken.as_str(), "{item}");
    assert_eq!(item["doi"], "10.1000/reingest-vis", "{item}");
    for before in [mine, group] {
        let now = org
            .get_library_item(&alice_id, before.library_id, &taken)
            .await
            .expect("the read")
            .expect("the item");
        assert_eq!(
            (&now.title, &now.doi, &now.visibility),
            (&before.title, &before.doi, &before.visibility)
        );
    }
    // An item at the key with no DOI is the work's: it is written, and given its DOI.
    let draft_key = deterministic_item_key("arxiv:2402.00002");
    org.upsert_library_item(&UpsertLibraryItem {
        item_key: draft_key.clone(),
        visibility: LibraryVisibility::Owner,
        doi: None,
        ..another(ZoteroLibraryId::User(1), LibraryVisibility::Owner, "Draft")
    })
    .await
    .expect("a draft");
    let draft = item_of(&ingest(&ts, TEST_WS, "arXiv:2402.00002").await, "the draft");
    assert_eq!(draft["itemKey"], draft_key.as_str(), "{draft}");
    assert_eq!(draft["doi"], "10.48550/arXiv.2402.00002", "{draft}");
    assert_eq!(draft["title"], "A Draft Without a DOI", "{draft}");
    mock.abort();
    ts.teardown().await;
}

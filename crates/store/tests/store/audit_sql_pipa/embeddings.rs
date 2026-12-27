//! Regression tests for embedding pipeline re-queueing on restore/cancel (Item 4)
//! and claim-time `source_text` exclusions (Item 5).

use fvoci_model::dav::DavWriteGuard;
use fvoci_model::{Container, ContainerVisibility, new_id};
use fvoci_store::dav::{DavRestoreOutcome, DavTrashTarget};
use fvoci_store::embeddings::{EmbeddingSource, Written};
use fvoci_store::paper::prepare_pages_for_storage;
use fvoci_store::{OrgDeletionAsked, Store, WorkspaceTrashing};

use super::{BoardFlavor, T0, first_page, join_as_admin, seed_board_with_doc, soft_delete};
use super::{insert_card_with_files, mark, save_doc_file, trip_note};
use crate::calls::read;
use crate::common::{self, TestStore};
use crate::embeddings::{activate, embed, model, take_all};
use crate::paper_rag::upload_dav_file;
use crate::webhooks::admin;

/// An organization whose sources are embedded, its administrator, and a workspace of it.
struct Shelf<'a> {
    test: &'a TestStore,
    store: Store,
    org_id: String,
    alice: String,
    workspace: String,
}

impl<'a> Shelf<'a> {
    /// The test's organization, whose jobs are of the model from the start.
    async fn start(test: &'a TestStore, model_name: &str) -> Self {
        let alice = admin(test, "emb_alice").await;
        let shelf = Self {
            test,
            store: test.store.clone(),
            org_id: test.org_id.clone(),
            workspace: common::workspace_of(test, &[&alice]).await,
            alice,
        };
        activate(test, &test.org_id, &model(model_name)).await;
        assert_eq!(shelf.taken().await, [], "nothing to embed yet");
        shelf
    }

    /// Another organization, which can be deleted.
    async fn disposable(test: &'a TestStore, model_name: &str) -> Self {
        let alice = admin(test, "emb_alice").await;
        let (org_id, workspace) = common::organization(test, "Disposable").await;
        let store = test.for_org(&org_id).expect("an organization");
        join_as_admin(&store, &org_id, &alice).await;
        common::works_in(&store, &workspace, &alice).await;
        activate(&store, &org_id, &model(model_name)).await;
        Self {
            test,
            store,
            org_id,
            alice,
            workspace,
        }
    }

    /// Puts a board in the workspace: what its card and its file have to embed.
    async fn board(&self, workspace: &str, flavor: BoardFlavor, tag: &str) -> Vec<EmbeddingSource> {
        let (card, file) =
            seed_board_with_doc(&self.store, workspace, &self.alice, flavor, tag).await;
        vec![EmbeddingSource::Block(card), EmbeddingSource::File(file)]
    }

    /// Puts a paper of one page in the workspace's library: its identifier.
    async fn paper(&self, workspace: &str, seed: u8) -> String {
        let root = self.store.ensure_workspace_root(workspace, &self.alice);
        let (root, name) = (root.await.expect("dav root").id, format!("{seed}.pdf"));
        let file = upload_dav_file(&self.store, &root, &name, &self.alice, seed).await;
        let pages = prepare_pages_for_storage(&[(1, format!("page of {name}"))]);
        let written = self
            .store
            .replace_library_pages(&file.id, &file.etag, &pages);
        assert!(written.await.expect("asked"), "the page of {name}");
        file.id
    }

    /// How many jobs the organization has in the queue.
    async fn queued(&self) -> usize {
        let org_id = &self.org_id;
        let queued = format!("SELECT 1::text FROM embedding_jobs WHERE org_id = '{org_id}'");
        read(&self.test.system(), queued).await.len()
    }

    /// What a worker takes to embed, sorted.
    async fn taken(&self) -> Vec<EmbeddingSource> {
        let jobs = take_all(&self.store, &self.org_id).await;
        sorted(jobs.into_iter().map(|job| job.source).collect())
    }

    /// Asserts that a worker takes nothing, and that nothing is left in the queue.
    async fn is_dropped(&self, what: &str) {
        assert_eq!(self.taken().await, [], "{what}: nothing is taken");
        assert_eq!(self.queued().await, 0, "{what}: the jobs are dropped");
    }

    /// Embeds with the model what is to be embedded, and says how much that was.
    async fn embed_all(&self, model_name: &str) -> usize {
        let jobs = take_all(&self.store, &self.org_id).await;
        for job in &jobs {
            let written = embed(&self.store, &self.org_id, job, &model(model_name), &[1]).await;
            assert_eq!(written, Written::Written, "{:?}", job.source);
        }
        jobs.len()
    }

    async fn trash(&self, workspace: &str) {
        let trashed = self.store.trash_workspace(workspace, &self.alice).await;
        assert_eq!(trashed.expect("asked"), WorkspaceTrashing::Done, "trashed");
    }

    async fn restore(&self, workspace: &str) {
        let restored = self.store.restore_workspace(workspace, &self.alice).await;
        restored.expect("the workspace is restored");
    }

    async fn trash_paper(&self, id: &str) {
        let guard = DavWriteGuard::default();
        let deleted = self.store.delete_dav_node(id, &self.alice, &guard).await;
        deleted.expect("the paper is trashed");
    }

    async fn restore_paper(&self, id: &str) {
        let trash = DavTrashTarget::Workspace {
            workspace_id: &self.workspace,
            also_personal_of: None,
        };
        let restored = self.store.restore_deleted_dav_node(trash, id).await;
        let is_restored = matches!(restored, Ok(DavRestoreOutcome::Restored(_)));
        assert!(is_restored, "the paper is restored");
    }

    /// Asks for the deletion of the organization, and has it cancelled; meanwhile
    /// nothing is embedded.
    async fn ask_deletion_and_cancel(&self) {
        let ends = T0 + 86_400_000;
        let asked = self
            .store
            .ask_org_deletion(&self.alice, "Disposable", T0, ends);
        let is_scheduled = matches!(asked.await, Ok(OrgDeletionAsked::Scheduled(_)));
        assert!(is_scheduled, "the deletion is scheduled");
        self.is_dropped("of an organization to be deleted").await;
        let cancelled = self.store.cancel_org_deletion(&self.alice, T0 + 1_000);
        assert!(cancelled.await.expect("asked"), "the deletion is cancelled");
    }
}

fn sorted(mut sources: Vec<EmbeddingSource>) -> Vec<EmbeddingSource> {
    sources.sort();
    sources
}

/// The board's sources and the first page of the paper, sorted.
fn with_paper(mut board: Vec<EmbeddingSource>, paper: &str) -> Vec<EmbeddingSource> {
    board.push(first_page(paper));
    sorted(board)
}

/// Item 4 (a, b): Restoring a trashed workspace re-enqueues eligible blocks, files, and
/// workspace DAV library pages (while keeping templates excluded) both after a model
/// switch/activation and after a worker claimed and dropped pending jobs while trashed.
#[tokio::test]
async fn restore_workspace_requeues_eligible_embeddings() {
    let test = common::setup().await;
    let shelf = Shelf::start(&test, "restore-v0").await;
    // (a) Trash workspace W -> activate model -> restore W -> taken are W's sources, and
    // not the template's.
    let ws = &shelf.workspace;
    let board = shelf.board(ws, BoardFlavor::Live, "wsa").await;
    shelf.board(ws, BoardFlavor::Template, "tpla").await;
    let of_a = with_paper(board, &shelf.paper(ws, 31).await);
    shelf.trash(ws).await;
    activate(&test, &test.org_id, &model("restore-v1")).await;
    shelf.is_dropped("trashed before the model").await;
    shelf.restore(ws).await;
    assert_eq!(shelf.taken().await, of_a, "restored after the model");

    // (b) Model already active -> create in W2 -> trash W2 -> worker drops pending jobs ->
    // restore W2 without editing -> taken are W2's card & file.
    let ws = common::workspace_of(&test, &[&shelf.alice]).await;
    let of_b = shelf.board(&ws, BoardFlavor::Live, "wsb").await;
    let before = shelf.queued().await;
    shelf.trash(&ws).await;
    assert_eq!(shelf.taken().await, [], "the trashed workspace's");
    assert_eq!(shelf.queued().await, before - 2, "its jobs are dropped");
    shelf.restore(&ws).await;
    assert_eq!(shelf.taken().await, sorted(of_b), "without an edit");
}

/// Item 4 (c): Restoring a trashed DAV file re-enqueues its library pages in the same tx.
#[tokio::test]
async fn dav_restore_requeues_embeddings() {
    let test = common::setup().await;
    let shelf = Shelf::start(&test, "dav-v1").await;
    let paper = shelf.paper(&shelf.workspace, 41).await;
    shelf.trash_paper(&paper).await;
    shelf.is_dropped("a trashed paper").await;
    shelf.restore_paper(&paper).await;
    assert_eq!(shelf.taken().await, [first_page(&paper)]);
}

/// Item 4 (d) and N2: Cancelling a scheduled organization deletion re-enqueues eligible org
/// sources, and skips those that already have current-model vectors.
#[tokio::test]
async fn org_deletion_cancel_requeues_what_has_no_current_vectors() {
    let test = common::setup().await;
    let shelf = Shelf::disposable(&test, "org-cancel-v1").await;
    let done = shelf
        .board(&shelf.workspace, BoardFlavor::Live, "done")
        .await;
    shelf.ask_deletion_and_cancel().await;
    let taken = shelf.taken().await;
    assert_eq!(taken, sorted(done), "all of it is queued again");
}

/// N2: Cancelling a scheduled organization deletion skips sources that already have
/// current-model vectors while re-queueing sources missing them.
#[tokio::test]
async fn org_deletion_cancel_skips_sources_with_current_vectors() {
    let test = common::setup().await;
    let shelf = Shelf::disposable(&test, "n2-org-v1").await;
    let ws = &shelf.workspace;
    shelf.board(ws, BoardFlavor::Live, "done").await;
    assert_eq!(shelf.embed_all("n2-org-v1").await, 2);
    let missing = shelf.board(ws, BoardFlavor::Live, "miss").await;
    shelf.ask_deletion_and_cancel().await;
    assert_eq!(shelf.taken().await, sorted(missing), "the others alone");
}

/// Puts ten sources in the queue that are not embedded: of a template, a builtin board and
/// a trip, of a trashed workspace, and of a trashed paper.
async fn seed_ineligible_claim_sources(shelf: &Shelf<'_>) {
    let (test, alice, live) = (shelf.test, &shelf.alice, &shelf.workspace);
    shelf.board(live, BoardFlavor::Template, "ctpl").await;
    let mut builtin = Container {
        id: new_id(),
        workspace_id: live.clone(),
        visibility: ContainerVisibility::Open,
        title: "Builtin".to_owned(),
        ..Container::default()
    };
    let stored = test.insert_container(&mut builtin, alice).await;
    stored.expect("builtin board");
    mark(test, "containers", &builtin.id, "is_builtin = true").await;
    insert_card_with_files(test, &builtin.id, alice, "builtin card", "body", &[]).await;
    let (org, name) = (&test.org_id, "builtin.txt");
    save_doc_file(test, org, &builtin.id, name, name, ".txt", "builtin text").await;
    let note = trip_note(test, live, alice).await;
    let trip = test.get_block(&note).await.expect("the note").container_id;
    save_doc_file(test, org, &trip, "trip.txt", "trip.txt", ".txt", "trip doc").await;

    let trashed = common::workspace_of(test, &[alice]).await;
    shelf.board(&trashed, BoardFlavor::Live, "ctws").await;
    shelf.paper(&trashed, 51).await;
    shelf.trash(&trashed).await;
    let paper = shelf.paper(live, 52).await;
    shelf.trash_paper(&paper).await;
}

/// Item 5: Directly verifies every claim-time `source_text` exclusion in
/// `embeddings/jobs.rs:323-361` by activating the model FIRST so DB triggers enqueue
/// jobs for templates, builtins, trips, trashed workspaces, trashed DAV nodes, and
/// soft-deleted orgs, then asserting `take_all` returns none and deletes their queue rows.
#[tokio::test]
async fn claim_time_source_text_excludes_and_deletes_ineligible_jobs() {
    let test = common::setup().await;
    let shelf = Shelf::start(&test, "claim-v1").await;
    seed_ineligible_claim_sources(&shelf).await;
    assert_eq!(shelf.queued().await, 10, "all of them are enqueued");
    shelf.is_dropped("ineligible").await;

    shelf
        .board(&shelf.workspace, BoardFlavor::Live, "corg")
        .await;
    shelf.paper(&shelf.workspace, 53).await;
    assert_eq!(shelf.queued().await, 3);
    soft_delete(&test, "organizations", &test.org_id).await;
    shelf.is_dropped("of a deleted organization").await;
}

/// N2: Restoring a workspace or DAV file skips sources that already have vectors for the
/// active `(provider, model, dimensions)`, re-queues sources missing current-model vectors,
/// and re-queues sources whose existing vectors belong to a different model.
#[tokio::test]
async fn restore_workspace_and_dav_skip_sources_with_current_vectors() {
    let test = common::setup().await;
    let shelf = Shelf::start(&test, "n2-v1").await;
    let ws = &shelf.workspace;
    let paper = shelf.paper(ws, 61).await;
    let done = with_paper(shelf.board(ws, BoardFlavor::Live, "done").await, &paper);
    assert_eq!(shelf.embed_all("n2-v1").await, 3);
    assert_eq!(shelf.queued().await, 0);
    let missing = shelf.board(ws, BoardFlavor::Live, "miss").await;
    let missing = with_paper(missing, &shelf.paper(ws, 62).await);
    shelf.trash(ws).await;
    shelf.is_dropped("the trashed workspace's").await;
    shelf.restore(ws).await;
    assert_eq!(shelf.taken().await, missing, "without a vector alone");

    // The same of two papers that are trashed and restored: the first has its vector.
    let papers = [paper, shelf.paper(ws, 63).await];
    for paper in &papers {
        shelf.trash_paper(paper).await;
    }
    assert_eq!(shelf.taken().await, [], "trashed papers");
    for paper in &papers {
        shelf.restore_paper(paper).await;
    }
    assert_eq!(shelf.taken().await, [first_page(&papers[1])]);

    // After a switch to another model, what has a vector of the first is queued too.
    shelf.trash(ws).await;
    let revision = test.org_embeddings().await.expect("read rev").revision;
    let another = model("n2-v2");
    let switched = test.activate_embeddings(Some(&another), revision).await;
    assert!(switched.expect("asked"), "another model is active");
    shelf.restore(ws).await;
    let taken = shelf.taken().await;
    let is_queued = done.iter().all(|source| taken.contains(source));
    assert!(is_queued, "stale: {done:?} of {taken:?}");
}

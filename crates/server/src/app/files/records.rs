//! The files a container has under several stored names, read together.

use fvoci_model::ListedFile;
use unicode_normalization::UnicodeNormalization as _;

use crate::app::App;
use crate::error::AppError;

impl App {
    /// Lists the files the container `container_id` has under `stored_names`, oldest
    /// first, each as [`App::file_record`] answers of it and once however often it is
    /// named, in one lookup however many are named: nothing for a name the container
    /// has no file of, or that is another container's file.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the lookup fails.
    pub async fn files_named(
        &self,
        container_id: &str,
        stored_names: &[&str],
    ) -> Result<Vec<ListedFile>, AppError> {
        let named: Vec<&str> = stored_names
            .iter()
            .copied()
            .filter(|name| !name.is_empty())
            .collect();
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let mut files = self.store().files_named(container_id, &named).await?;
        for file in &mut files {
            file.name = file.name.nfc().collect();
        }
        files.sort_by(|a, b| (a.created_at, &a.file_id).cmp(&(b.created_at, &b.file_id)));
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    //! The files a body shows, as the read of an item for a model lists them: as a lookup
    //! of each found them, in one call of the store however many the body names, and
    //! never a file of another container, a diary's least of all.

    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use fvoci_model::{
        Body, Container, ContainerKind, ContainerVisibility, DiaryMaking, ENTRIES_PER_DIARY,
        FileRecord, ListedFile, NewDiaryEntry, NewPage, PageLimits, Session, User, Workspace,
        WorkspaceRole, new_id,
    };
    use fvoci_store::{Call, Observer, Store};
    use serde_json::{Value, json};

    use crate::app::App;

    /// Counts the calls of the store.
    #[derive(Debug)]
    struct Calls(Arc<AtomicUsize>);

    impl Observer for Calls {
        fn called(&self, _: Call) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }

        fn waited_for_connection(&self, _: Duration) {}
    }

    /// A wiki and a board of one workspace of the organization, and a diary in the own
    /// space of the person who made them, with a handle that reaches that space.
    struct Scene {
        reader: Session,
        workspace: String,
        wiki: String,
        board: String,
        own_workspace: String,
        diary: String,
        own: Store,
    }

    async fn scene(app: &App) -> Scene {
        let store = app.store();
        let mut user = User {
            id: new_id(),
            username: "reader".to_owned(),
            email: "reader@example.com".to_owned(),
            ..User::default()
        };
        store.create_user(&mut user).await.expect("the user");
        let workspace = Workspace {
            id: new_id(),
            ..Workspace::default()
        };
        let made = store.create_workspace(&workspace).await;
        made.expect("the workspace");
        let joined = store.add_workspace_member(&workspace.id, &user.id, WorkspaceRole::Member);
        joined.await.expect("the user works in the workspace");
        let container = |kind, workspace_id: &str| Container {
            id: new_id(),
            workspace_id: workspace_id.to_owned(),
            kind,
            visibility: ContainerVisibility::Private,
            created_by: user.id.clone(),
            title: "Read".to_owned(),
            ..Container::default()
        };
        let (mut wiki, mut board) = (
            container(ContainerKind::Wiki, &workspace.id),
            container(ContainerKind::Board, &workspace.id),
        );
        for container in [&mut wiki, &mut board] {
            let stored = store.insert_container_with_admin(container, &user.id).await;
            stored.expect("the container");
        }
        let found = store.own_space_workspace_of(&user.id).await;
        let own_workspace = found.expect("asked").expect("a space of their own");
        // The own space as the person's session enters it.
        let session = Session {
            id: new_id(),
            user_id: user.id.clone(),
            ..Session::default()
        };
        let entered = app.enter_workspace(&session, &own_workspace).await;
        let entered = entered.expect("asked").expect("their own space opens");
        let own = entered.app.store().clone();
        let diary = container(ContainerKind::Diary, &own_workspace);
        let diary = own
            .create_diary(diary, &user.id, DiaryMaking::Another)
            .await;
        Scene {
            reader: session,
            workspace: workspace.id,
            wiki: wiki.id,
            board: board.id,
            diary: diary.expect("a diary in the own space").diary.id,
            own_workspace,
            own,
        }
    }

    /// Records `count` files of the container under stored names that begin with `tag`,
    /// two of an age, a later one older than those before it, each under a decomposed
    /// name. Answers with the stored names.
    async fn files(store: &Store, container_id: &str, tag: &str, count: usize) -> Vec<String> {
        let mut names = Vec::with_capacity(count);
        for n in 0..count {
            let stored_name = format!("{tag}{n:03}.png");
            let age = i64::try_from(n / 2).expect("a small number");
            let file = FileRecord {
                id: new_id(),
                container_id: container_id.to_owned(),
                stored_name: stored_name.clone(),
                created_at: 1_800_000_000_000 - age,
                path: format!("boards/{container_id}/{stored_name}"),
                name: format!("re\u{301}sume\u{301} {n}.png"),
                extension: ".png".to_owned(),
                size: 7 + age,
                ..FileRecord::default()
            };
            let saved = store.save_file_record(&file).await;
            saved.expect("the file is recorded");
            names.push(stored_name);
        }
        names
    }

    /// A body that shows the files `names`, an image for each, and the first of them
    /// again as a file to download.
    fn showing(names: &[String]) -> Body {
        let mut nodes: Vec<Value> = names
            .iter()
            .map(|name| json!({"type": "image", "attrs": {"fileId": name}}))
            .collect();
        if let Some(first) = names.first() {
            nodes.push(json!({"type": "file", "attrs": {"fileId": first}}));
        }
        Body::from_stored(json!({"type": "doc", "content": nodes}))
    }

    /// The files of the container that `body` names as they were listed before: a
    /// lookup for each name, oldest first.
    async fn one_by_one(app: &App, container_id: &str, body: &Body) -> Vec<ListedFile> {
        let mut files = Vec::new();
        for file_id in body.file_ids() {
            let record = app.file_record(container_id, file_id).await;
            if let Some(record) = record.expect("looked up") {
                files.push(ListedFile::from(record));
            }
        }
        files.sort_by(|a, b| (a.created_at, &a.file_id).cmp(&(b.created_at, &b.file_id)));
        files
    }

    /// What the test of an item's read is given, which may not name the store
    /// (`api/mcp/reads/items.rs`): a reader, two pages of a wiki of theirs that show its
    /// files, and an entry of their own diary.
    pub(crate) struct Shown {
        /// The reader's session: a member of the workspace, and the owner of the space.
        pub(crate) reader: Session,
        pub(crate) workspace: String,
        pub(crate) wiki: String,
        /// The page that shows four files of the wiki, and the page that shows twelve.
        pub(crate) few: String,
        pub(crate) many: String,
        /// What a lookup of each lists of the four.
        pub(crate) few_listed: Vec<ListedFile>,
        pub(crate) own_workspace: String,
        pub(crate) diary: String,
        pub(crate) entry: String,
        /// The calls of the store since this was last set to nothing.
        pub(crate) calls: Arc<AtomicUsize>,
    }

    impl App {
        /// Makes what [`Shown`] tells of, and counts the calls of the store from then on.
        pub(crate) async fn test_pages_that_show_files(&self) -> Shown {
            let calls = Arc::new(AtomicUsize::new(0));
            let observed = self.store().observe(Box::new(Calls(Arc::clone(&calls))));
            assert!(observed, "the store of a test has no observer of its own");
            let scene = scene(self).await;
            let (store, user_id) = (self.store(), &scene.reader.user_id);
            let four = files(store, &scene.wiki, "a", 4).await;
            let mut twelve = files(store, &scene.wiki, "c", 8).await;
            twelve.extend(four.iter().cloned());
            let mut pages = Vec::new();
            for names in [&four, &twelve] {
                let new = NewPage {
                    title: format!("Shows {}", names.len()),
                    ..NewPage::default()
                };
                let (body, limits) = (Some(showing(names)), PageLimits::default());
                let made = store.create_page_with_body(&scene.wiki, &new, body, limits, user_id);
                pages.push(made.await.expect("the page is made").first.id);
            }
            let few_listed = one_by_one(self, &scene.wiki, &showing(&four)).await;
            let day = "2026-11-21";
            let new = NewDiaryEntry {
                date: day.to_owned(),
                mood: None,
                weather: String::new(),
                place: String::new(),
            };
            let (own, date) = (&scene.own, day.parse().expect("a day"));
            let entry = own.create_diary_entry(&scene.diary, date, new, ENTRIES_PER_DIARY, user_id);
            let entry = entry.await.expect("the entry is made").entry.id;
            let many = pages.pop().expect("two pages");
            let few = pages.pop().expect("two pages");
            Shown {
                reader: scene.reader,
                workspace: scene.workspace,
                wiki: scene.wiki,
                few,
                many,
                few_listed,
                own_workspace: scene.own_workspace,
                diary: scene.diary,
                entry,
                calls,
            }
        }
    }

    /// A page of a wiki whose body names four files of the wiki, two of a board, two of
    /// the reader's own diary, one that is gone and one of no name. The four are listed,
    /// oldest first and under their composed names, exactly as a lookup of each lists
    /// them, in one call of the store where that took nine; and so are twelve, in one
    /// call still, also after more names than a statement binds. A name given on both
    /// sides of that many names its file once. No name takes none.
    #[tokio::test]
    #[ignore = "needs PostgreSQL: cargo xtask test runs it"]
    async fn the_files_of_a_body_are_listed_as_one_by_one_in_one_call_of_the_store() {
        App::with_test_upload_org(1, |app| async move {
            let calls = Arc::new(AtomicUsize::new(0));
            let observed = app.store().observe(Box::new(Calls(Arc::clone(&calls))));
            assert!(observed, "the store of a test has no observer of its own");
            // How many calls of the store there were since this was last asked.
            let took = || calls.swap(0, Ordering::SeqCst);
            let Scene {
                wiki,
                board,
                diary,
                own,
                ..
            } = scene(&app).await;
            let few = files(app.store(), &wiki, "a", 4).await;
            let mut strangers = files(app.store(), &board, "b", 2).await;
            strangers.extend(files(&own, &diary, "d", 2).await);
            strangers.extend(["gone.png".to_owned(), String::new()]);
            let named: Vec<String> = few.iter().rev().chain(&strangers).cloned().collect();
            let body = showing(&named);
            took();

            let listed = app.files_named(&wiki, &body.file_ids()).await;
            let listed = listed.expect("listed");
            assert_eq!(took(), 1, "ten names");
            let before = one_by_one(&app, &wiki, &body).await;
            assert_eq!(took(), 9, "a call for each name but the empty one");
            assert_eq!(json!(listed), json!(before));
            let ids: Vec<&str> = listed.iter().map(|file| file.file_id.as_str()).collect();
            assert_eq!(ids, ["a002.png", "a003.png", "a000.png", "a001.png"]);
            let composed = |file: &ListedFile| file.name.starts_with("r\u{e9}sum\u{e9} ");
            assert!(listed.iter().all(composed), "{listed:?}");
            // The diary's files are there, for who asks its own space of them.
            let private = own.files_named(&diary, &["d000.png", "d001.png"]);
            assert_eq!(private.await.expect("read").len(), 2);

            let more = files(app.store(), &wiki, "c", 8).await;
            let named: Vec<String> = strangers.iter().chain(&more).chain(&few).cloned().collect();
            let body = showing(&named);
            took();
            let listed = app.files_named(&wiki, &body.file_ids()).await;
            let listed = listed.expect("listed");
            assert_eq!(took(), 1, "three times as many files");
            assert_eq!(listed.len(), 12);
            assert_eq!(json!(listed), json!(one_by_one(&app, &wiki, &body).await));

            let mut many: Vec<String> = (0..500).map(|n| format!("x{n}.png")).collect();
            many.extend(named);
            let body = showing(&many);
            took();
            let listed = app.files_named(&wiki, &body.file_ids()).await;
            assert_eq!(listed.expect("listed").len(), 12, "past five hundred names");
            assert_eq!(took(), 1, "the statements of one call");
            // A name given in two statements' worth of names names its file once.
            let mut twice: Vec<&str> = vec![few[0].as_str()];
            twice.extend(many.iter().take(500).map(String::as_str));
            twice.push(few[0].as_str());
            let listed = app.files_named(&wiki, &twice).await.expect("listed");
            let ids: Vec<&str> = listed.iter().map(|file| file.file_id.as_str()).collect();
            assert_eq!(
                ids,
                [few[0].as_str()],
                "named before and after five hundred"
            );
            took();
            let listed = app.files_named(&wiki, &[""]).await;
            assert_eq!(listed.expect("listed").len(), 0, "no name names no file");
            assert_eq!(took(), 0, "and asks the store nothing");
        })
        .await;
    }
}

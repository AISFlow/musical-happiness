//! What an organization's administrators change of it: the roles of its members, its
//! workspaces and their trash, joining a workspace as its administrator, and the audit
//! log that records it and is never changed.

use fvoci_model::{
    AuditAction, Block, BlockType, Container, ContainerRole, ContainerVisibility, FileRecord,
    InstanceRole, OrgRole, OrganizationPatch, Workspace, WorkspaceRole, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    AuditEntry, AuditPlace, BodyBefore, Joining, LooseState, MemberAdded, OrgRoleChange, Paging,
    Purged, Standing, Store, StoreError, Taken, Tenant, WorkspaceTrashing,
};

use crate::calls::{not_found, read, run};
use crate::common::{self, TestStore};
use crate::rows::member;

/// The test's organization and an administrator of it.
struct Org {
    test: TestStore,
    admin: String,
}

impl std::ops::Deref for Org {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

/// A workspace that is not stored yet.
fn titled(title: &str) -> Workspace {
    Workspace {
        id: new_id(),
        title: title.to_owned(),
        ..Workspace::default()
    }
}

/// A user who is a member of the test's organization with the role: a user made through
/// its handle joins it. An administrator of it administers the instance, as the two
/// are one for now.
async fn org_member(test: &TestStore, username: &str, role: OrgRole) -> String {
    let user_id = common::user(test, username).await;
    let (is_admin, role) = (role == OrgRole::Admin, role.as_str());
    let in_org =
        format!("UPDATE organization_members SET role = '{role}' WHERE user_id = '{user_id}'");
    run(test, in_org).await;
    let in_instance = format!("UPDATE users SET is_admin = {is_admin} WHERE id = '{user_id}'");
    run(test, in_instance).await;
    user_id
}

impl Org {
    async fn start() -> Self {
        let test = common::setup().await;
        let admin = org_member(&test, "admin", OrgRole::Admin).await;
        Self { test, admin }
    }

    async fn admin_named(&self, username: &str) -> String {
        org_member(self, username, OrgRole::Admin).await
    }

    async fn member_named(&self, username: &str) -> String {
        org_member(self, username, OrgRole::Member).await
    }

    /// A workspace with the name, made by the administrator.
    async fn workspace(&self, name: &str) -> String {
        let workspace = titled(name);
        let made = self.create_named_workspace(&workspace, &self.admin).await;
        made.expect("the workspace is made");
        workspace.id
    }

    /// Makes the user a member of the workspace.
    async fn works(&self, user_id: &str, workspace_id: &str, role: WorkspaceRole) {
        let added = self.add_workspace_member(workspace_id, user_id, role).await;
        added.expect("a member of the workspace");
    }

    /// A private board of the workspace whose admin is `user_id`.
    async fn board(&self, workspace_id: &str, user_id: &str) -> String {
        let mut board = Container {
            id: new_id(),
            workspace_id: workspace_id.to_owned(),
            visibility: ContainerVisibility::Private,
            ..Container::default()
        };
        common::works_in(self, workspace_id, user_id).await;
        let stored = self.insert_container_with_admin(&mut board, user_id).await;
        stored.expect("the board is stored");
        board.id
    }

    async fn join(&self, workspace_id: &str, user_id: &str) -> Joining {
        let joined = self.join_workspace_as_org_admin(workspace_id, user_id);
        joined.await.expect("asked")
    }

    /// Whether the user left what they had joined.
    async fn leave(&self, workspace_id: &str, user_id: &str) -> bool {
        let left = self.leave_workspace_as_org_admin(workspace_id, user_id);
        left.await.expect("asked")
    }

    async fn set_role(&self, user_id: &str, role: OrgRole, by: &str) -> OrgRoleChange {
        let changed = self.set_org_role(user_id, role, by).await;
        changed.expect("asked")
    }

    async fn trash(&self, workspace_id: &str, by: &str) -> WorkspaceTrashing {
        let trashed = self.trash_workspace(workspace_id, by).await;
        trashed.expect("asked")
    }

    async fn purge(&self, workspace_id: &str, cutoff: i64) -> Purged {
        let purged = self.purge_workspace(workspace_id, cutoff).await;
        purged.expect("asked")
    }

    /// Puts the organization out of use (`deleted_at` set), or back in use (`None`).
    async fn set_deleted(&self, deleted_at: Option<i64>) {
        let value = deleted_at.map_or_else(|| "NULL".to_owned(), time_sql);
        let org_id = &self.org_id;
        let set = format!("UPDATE organizations SET deleted_at = {value} WHERE id = '{org_id}'");
        run(self, set).await;
    }

    /// Asserts that the workspace's audit log says this alone, as `(action, actor, subject)`.
    #[track_caller]
    fn says(
        &self,
        workspace_id: &str,
        expected: &[(AuditAction, &str, &str)],
    ) -> impl Future<Output = ()> {
        let at = std::panic::Location::caller();
        async move {
            let log = self.get_audit_log(workspace_id).await;
            let log = log.expect("the log is read");
            let said = log.iter().map(|entry| {
                let actor = entry.actor.person_id().unwrap_or_default();
                (entry.action, actor, entry.subject_id.as_str())
            });
            assert_eq!(said.collect::<Vec<_>>(), expected, "{at}");
        }
    }

    /// What the records of the organization itself say, as `(action, target)`.
    async fn records(&self) -> Vec<(AuditAction, String)> {
        let every = Paging {
            page: 0,
            per_page: std::num::NonZeroU32::new(1000).expect("a page size"),
        };
        let records = self.audit_records(AuditPlace::Organization, every).await;
        let records = records.expect("the organization's records").into_iter();
        let said = records.map(|record| (record.action, record.target_id));
        said.collect()
    }

    /// What the user is in the workspace; `None` for no member.
    async fn role_in(&self, workspace_id: &str, user_id: &str) -> Option<WorkspaceRole> {
        let access = self.resolve_workspace(user_id, workspace_id).await;
        let access = access.expect("the membership is read");
        access.map(|access| access.workspace_role)
    }

    /// The role the user has on the board themselves; `None` for no member.
    async fn role_on(&self, board_id: &str, user_id: &str) -> Option<ContainerRole> {
        match self.get_member_for_container(board_id, user_id).await {
            Ok(member) => Some(member.role),
            Err(error) if error.is_not_found() => None,
            Err(error) => panic!("the member is not read: {error}"),
        }
    }

    async fn runs_the_instance(&self, user_id: &str) -> bool {
        let user = self.get_user_by_id(user_id).await;
        user.expect("the user").is_admin
    }
}

fn file_of(board_id: &str, stored_name: &str) -> FileRecord {
    FileRecord {
        id: new_id(),
        container_id: board_id.to_owned(),
        stored_name: stored_name.to_owned(),
        name: format!("uploaded as {stored_name}"),
        extension: ".png".to_owned(),
        size: 2048,
        path: format!("boards/{board_id}/{stored_name}"),
        created_at: 1,
        ..FileRecord::default()
    }
}

/// A workspace in the trash goes for good as its boards do: they, the boards it had in
/// the trash, their blocks and their files go, the objects of the files are doomed,
/// and its members, categories and audit log go with it. Another workspace's board and
/// file stay, and so does what is recorded of the organization.
#[tokio::test]
async fn a_workspace_in_the_trash_goes_for_good_as_its_boards_do() {
    let org = Org::start().await;
    let admin = &org.admin;
    let doomed = org.workspace("Doomed").await;
    let kept = org.workspace("Kept").await;
    let board = org.board(&doomed, admin).await;
    let trashed_before = org.board(&doomed, admin).await;
    let other = org.board(&kept, admin).await;
    let files = [
        file_of(&board, "7a.png"),
        file_of(&trashed_before, "7b.png"),
    ];
    for file in files.iter().chain([&file_of(&other, "7c.png")]) {
        let saved = org.save_file_record(file).await;
        saved.expect("the file is recorded");
    }
    let deleted = org.delete_container(&trashed_before, admin).await;
    deleted.expect("a board of it is in the trash already");
    assert_eq!(org.join(&doomed, admin).await, Joining::Joined);

    // In use, or in the trash since the cutoff or later, it stays.
    let nothing = Purged::default();
    assert_eq!(org.purge(&doomed, i64::MAX).await, nothing, "in use");
    assert_eq!(org.trash(&doomed, admin).await, WorkspaceTrashing::Done);
    assert_eq!(org.purge(&doomed, 1).await, nothing, "trashed later");

    // Also of an organization no longer in use, whose trash is still emptied.
    org.set_deleted(Some(5)).await;
    let mut purged = org.purge(&doomed, i64::MAX).await;
    org.set_deleted(None).await;
    purged.files.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(purged.files, files, "the files of both of its boards");
    assert_eq!(purged.records, 2, "its two boards");
    let mut objects = org.loose_objects().await.expect("the listed objects");
    objects.retain(|object| object.state == LooseState::Doomed);
    let paths: Vec<&String> = objects.iter().map(|object| &object.path).collect();
    let theirs = files.each_ref().map(|file| &file.path);
    assert_eq!(paths, theirs, "the objects of its files, and no other");
    for workspace in org.org_workspaces(admin).await.expect("listed") {
        assert_ne!(workspace.id, doomed);
    }
    org.says(&doomed, &[]).await;
    for board_id in [&board, &trashed_before] {
        not_found(org.get_container(board_id).await);
        not_found(org.get_deleted_container(board_id).await);
    }
    let stays = org.get_container(&other).await;
    stays.expect("the other board stays");
    let stays = org.get_file_record(&other, "7c.png").await;
    stays.expect("the other board's file stays");
    let records = org.records().await;
    let deletion = (AuditAction::WorkspaceDeleted, doomed);
    assert!(records.contains(&deletion), "it stays: {records:?}");
}

/// A record of the audit log is not changed, and is not removed while its workspace is
/// there, past the store too; nor is a record of the organization.
#[tokio::test]
async fn a_record_of_the_audit_log_is_never_changed_or_removed() {
    let org = Org::start().await;
    let workspace = org.workspace("Kept").await;
    org.join(&workspace, &org.admin).await;
    for statement in [
        "UPDATE audit_log SET action = 'org_admin_left'",
        &format!("UPDATE audit_log SET created_at = {}", time_sql(0)),
        "DELETE FROM audit_log",
        "DELETE FROM audit_log WHERE workspace_id IS NULL",
    ] {
        let refused = org.execute_unchecked(statement).await;
        assert!(refused.is_err(), "{statement}: {refused:?}");
    }
    let joined = (AuditAction::OrgAdminJoined, &*org.admin, "");
    org.says(&workspace, &[joined]).await;
}

/// An administrator of the organization who joins a workspace is its administrator,
/// and leaving gives back what they were: a member with their role, and the role on a
/// board they had before, without the roles they gave themselves meanwhile. One who
/// was no member is none again. Each step is recorded in the workspace.
#[tokio::test]
async fn leaving_a_workspace_joined_gives_back_what_one_was() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let owner = org.member_named("owner").await;
    let workspace = org.workspace("Work").await;
    for user in [admin, &owner] {
        org.works(user, &workspace, WorkspaceRole::Member).await;
    }
    let had = org.board(&workspace, admin).await;
    let taken = org.board(&workspace, &owner).await;

    assert_eq!(org.join(&workspace, admin).await, Joining::Joined);
    let again = org.join(&workspace, admin).await;
    assert_eq!(again, Joining::Already, "nothing changes for its admin");
    let role = org.role_in(&workspace, admin).await;
    assert_eq!(role, Some(WorkspaceRole::Admin));
    let entry = AuditEntry::new(&workspace, admin, AuditAction::SelfAddedToContainer, &taken);
    let as_viewer = member(&taken, admin, ContainerRole::Viewer);
    let added = org.add_member_recorded(&as_viewer, &entry).await;
    added.expect("they make themselves a member of a private board");

    assert!(org.leave(&workspace, admin).await);
    let not_joined = org.leave(&workspace, &owner).await;
    assert!(!not_joined, "who did not join stays as they are");
    let role = org.role_in(&workspace, admin).await;
    assert_eq!(role, Some(WorkspaceRole::Member), "a member again");
    let role = org.role_on(&had, admin).await;
    assert_eq!(role, Some(ContainerRole::Admin), "had before");
    assert_eq!(org.role_on(&taken, admin).await, None, "gave themselves");
    let steps = [
        AuditAction::OrgAdminJoined,
        AuditAction::SelfAddedToContainer,
        AuditAction::OrgAdminLeft,
    ];
    org.says(&workspace, &steps.map(|step| (step, admin, "")))
        .await;
}

/// Who stops administering the organization is taken out of every workspace they
/// joined as its administrator, in use or in the trash: what they were before, or no
/// member. Each workspace records who did it to whom; the organization records the
/// change of the role.
#[tokio::test]
async fn who_stops_administering_the_organization_is_taken_out_of_what_they_joined() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let other = org.admin_named("other.admin").await;
    let was_member = org.workspace("Was member").await;
    let was_none = org.workspace("Was none").await;
    let in_the_trash = org.workspace("In the trash").await;
    org.works(admin, &was_member, WorkspaceRole::Guest).await;
    for workspace in [&was_member, &was_none, &in_the_trash] {
        assert_eq!(org.join(workspace, admin).await, Joining::Joined);
    }
    org.trash(&in_the_trash, &other).await;

    let demoted = org.set_role(admin, OrgRole::Member, &other).await;
    assert_eq!(demoted, OrgRoleChange::Done);
    let restored = org.restore_workspace(&in_the_trash, &other).await;
    restored.expect("restored");
    for (workspace, before) in [
        (&was_member, Some(WorkspaceRole::Guest)),
        (&was_none, None),
        (&in_the_trash, None),
    ] {
        assert_eq!(org.role_in(workspace, admin).await, before);
        let joined = (AuditAction::OrgAdminJoined, admin, "");
        let revoked = (AuditAction::OrgAdminRevoked, &*other, admin);
        org.says(workspace, &[joined, revoked]).await;
    }
    let asked = org.join(&was_none, admin).await;
    assert_eq!(asked, Joining::NoOrgAdmin, "a member does not join so");
}

/// The organization's last administrator stays one, and a user who is no member of it
/// is told so.
#[tokio::test]
async fn the_last_administrator_of_the_organization_stays_one() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let member = &org.member_named("member").await;
    for (user, role, by, expected) in [
        (admin, OrgRole::Member, admin, OrgRoleChange::LastAdmin),
        (&new_id(), OrgRole::Admin, admin, OrgRoleChange::NotAMember),
        (member, OrgRole::Admin, admin, OrgRoleChange::Done),
        // With another administrator, one steps down.
        (admin, OrgRole::Member, member, OrgRoleChange::Done),
        (member, OrgRole::Member, member, OrgRoleChange::LastAdmin),
    ] {
        assert_eq!(org.set_role(user, role, by).await, expected);
    }
}

/// A name is one workspace's among those in use: one in the trash leaves it to be
/// taken, and comes back only under a name nobody took meanwhile. The default
/// workspace is not put in the trash.
#[tokio::test]
async fn a_name_is_one_workspaces_in_use_and_the_default_one_stays() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let first = org.workspace("Design").await;
    let again = titled("Design");
    let taken = org.create_named_workspace(&again, admin).await;
    assert!(
        matches!(taken, Err(StoreError::Conflict(Taken::WorkspaceName))),
        "{taken:?}"
    );
    org.trash(&first, admin).await;
    let second = org.workspace("Design").await;
    let refused = org.restore_workspace(&first, admin).await;
    assert!(
        matches!(refused, Err(StoreError::Conflict(Taken::WorkspaceName))),
        "{refused:?}"
    );
    let renamed = org.rename_workspace(&second, "Design 2", admin).await;
    renamed.expect("renamed");
    let restored = org.restore_workspace(&first, admin).await;
    restored.expect("restored under its name");
    for (workspace, expected) in [
        (&org.workspace_id, WorkspaceTrashing::Default),
        (&new_id(), WorkspaceTrashing::NotFound),
    ] {
        assert_eq!(org.trash(workspace, admin).await, expected);
    }
}

/// Whatever a joined administrator made themselves on the workspace's boards goes when
/// the joining ends: a role raised on a board they read before is lowered again, and the
/// membership of a board made meanwhile goes. What they held before stays. A board deleted
/// while they were joined keeps in the trash what they held when they joined, and no more,
/// and so does one deleted before.
#[tokio::test]
async fn the_roles_on_boards_go_back_to_what_they_were_when_one_joined() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let owner = &org.member_named("owner").await;
    for in_the_trash in [false, true] {
        let workspace = org.workspace(&format!("trash: {in_the_trash}")).await;
        for user in [admin, owner] {
            org.works(user, &workspace, WorkspaceRole::Member).await;
        }
        let delete = async |board: &str| {
            if in_the_trash {
                let deleted = org.delete_container(board, admin).await;
                deleted.expect("deleted");
            }
        };
        let read = org.board(&workspace, owner).await;
        let as_viewer = member(&read, admin, ContainerRole::Viewer);
        org.add_member(&as_viewer).await.expect("a viewer of it");
        let theirs_before = org.board(&workspace, admin).await;
        delete(&theirs_before).await;

        org.join(&workspace, admin).await;
        let raised = member(&read, admin, ContainerRole::Admin);
        let raised = org.change_member(&raised).await;
        raised.expect("the admin raises their own role");
        let made = org.board(&workspace, admin).await;
        delete(&read).await;
        delete(&made).await;
        assert!(org.leave(&workspace, admin).await);
        for (board, expected) in [
            (theirs_before, Some(ContainerRole::Admin)),
            (read, Some(ContainerRole::Viewer)),
            (made, None),
        ] {
            if in_the_trash {
                let restored = org.undelete_container(&board, owner).await;
                restored.expect("restored");
            }
            let held = org.role_on(&board, admin).await;
            assert_eq!(held, expected, "in the trash: {in_the_trash}");
        }
    }
}

/// A change of the organization is made by its administrator alone, also one whose
/// request was let in before they stopped being one; and a role on a board is given as
/// its manager only by who still administers the workspace.
#[tokio::test]
async fn who_administers_no_more_changes_nothing() {
    let org = Org::start().await;
    let former = org.member_named("former").await;
    let workspace = org.workspace("Work").await;
    let board = org.board(&workspace, &org.admin).await;

    not_found(org.set_org_role(&former, OrgRole::Admin, &former).await);
    not_found(org.trash_workspace(&workspace, &former).await);
    not_found(org.rename_workspace(&workspace, "Mine", &former).await);
    let patch = OrganizationPatch {
        public_links: Some(false),
        ..OrganizationPatch::default()
    };
    not_found(org.update_organization(&patch, &former).await.map(|_| ()));
    let as_viewer = member(&board, &former, ContainerRole::Viewer);
    let action = AuditAction::SelfAddedToContainer;
    let entry = AuditEntry::new(&workspace, &former, action, &board);
    not_found(org.add_member_recorded(&as_viewer, &entry).await);
    org.says(&workspace, &[]).await;
}

/// The organization's administrators are the instance's for now: one made a member of
/// the organization stops administering the instance, unless they are its last
/// administrator, and a change through the instance is recorded as one through the
/// organization.
#[tokio::test]
async fn the_instance_and_the_organization_keep_one_administration() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let other = org.member_named("other").await;
    let made = org.set_user_admin(&other, InstanceRole::Administrator, admin);
    made.await.expect("made the instance's administrator");
    let demoted = org.set_role(admin, OrgRole::Member, &other).await;
    assert_eq!(demoted, OrgRoleChange::Done);
    assert!(!org.runs_the_instance(admin).await, "no more");
    let both = [AuditAction::OrgAdminRemoved, AuditAction::OrgAdminGranted];
    let both = both.map(|action| (action, org.org_id.clone()));
    assert_eq!(org.records().await, both, "the newest first");
}

/// Of several organizations, the instance's administrators are the oldest one's, the
/// instance's own: a change of a role in another changes nothing of the instance, either
/// way, and is never refused for the instance's sake. In the instance's own, who stops
/// administering it stops administering the instance.
#[tokio::test]
async fn the_instance_is_administered_through_its_own_organization_only() {
    // The only administrator of the instance, through the test's organization (the
    // oldest), and a plain member of the other.
    let org = Org::start().await;
    let instance_admin = org.admin.as_str();
    let (other_org, _) = common::organization(&org.scoped(Tenant::Unset), "Another").await;
    let theirs = org.for_org(&other_org).expect("an identifier");
    let their_admin = common::user(&theirs, "their-admin").await;
    let member = common::user(&theirs, "member").await;
    let at = time_sql(1);
    for statement in [
        format!(
            "UPDATE organization_members SET role = 'admin' \
             WHERE org_id = '{other_org}' AND user_id = '{their_admin}'"
        ),
        format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{other_org}', '{instance_admin}', 'member', {at})"
        ),
    ] {
        // Through the other organization's handle: its wall takes its rows only.
        run(&theirs, statement).await;
    }

    for (user, role) in [
        (&*member, OrgRole::Admin),
        (instance_admin, OrgRole::Admin),
        (instance_admin, OrgRole::Member),
    ] {
        let changed = theirs.set_org_role(user, role, &their_admin).await;
        assert_eq!(changed.expect("asked"), OrgRoleChange::Done, "{role:?}");
    }
    assert!(!org.runs_the_instance(&member).await, "another's admin");
    assert!(org.runs_the_instance(instance_admin).await, "still");

    let plain = org.member_named("plain").await;
    let second = org.admin_named("second").await;
    for (user, role) in [(&plain, OrgRole::Admin), (&second, OrgRole::Member)] {
        let changed = org.set_role(user, role, instance_admin).await;
        assert_eq!(changed, OrgRoleChange::Done);
        let runs = org.runs_the_instance(user).await;
        assert_eq!(runs, role == OrgRole::Admin, "as in its own organization");
    }
}

/// A card of the board with a body edited together, which names the card itself: its
/// document, a logged update, a version kept of the body, and what the body names.
async fn card_with_body(store: &Store, board_id: &str, user_id: &str) -> String {
    let id = new_id();
    let mut card = [Block {
        body: crate::body_links::body_naming("kept", &[&id]),
        container_id: board_id.to_owned(),
        block_type: BlockType::Card,
        id: id.clone(),
        ..Block::default()
    }];
    common::insert_blocks(store, &mut card, user_id).await;
    let made = store.create_body_doc(&id, b"a state", b"a digest").await;
    made.expect("a document is stored");
    let as_read = crate::body_docs::as_read(store, &id).await;
    let updates: [(&[u8], &str); 1] = [(b"an update", user_id)];
    let (before, editors) = (BodyBefore::Leave, [user_id]);
    let logged = store.append_body_updates(&id, &updates, as_read, &[], &editors, before);
    logged.await.expect("an update is logged");
    let kept = store.keep_body_version(&id).await;
    kept.expect("a version is kept");
    id
}

/// A workspace removed for good takes the documents of its cards' bodies, their logs,
/// the versions kept of the bodies, what the bodies name and the rows of the search with
/// it, as a board removed for good does; it keeps them in the trash, and another
/// workspace's stay.
#[tokio::test]
async fn a_workspace_purged_for_good_takes_the_documents_of_its_bodies() {
    const TABLES: [&str; 6] = [
        "body_docs",
        "body_updates",
        "body_versions",
        "body_version_editors",
        "body_links",
        "search_blocks",
    ];
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let doomed = org.workspace("Doomed").await;
    let kept = org.workspace("Kept").await;
    let gone = card_with_body(&org, &org.board(&doomed, admin).await, admin).await;
    let stays = card_with_body(&org, &org.board(&kept, admin).await, admin).await;
    let rows = async |expected: usize, what: &str| {
        for table in TABLES {
            let rows = read(&org.system(), format!("SELECT 'one' FROM {table}")).await;
            assert_eq!(rows.len(), expected, "{table}: {what}");
        }
    };
    rows(2, "one of each card").await;
    assert_eq!(org.trash(&doomed, admin).await, WorkspaceTrashing::Done);
    rows(2, "kept while it is in the trash").await;
    org.purge(&doomed, i64::MAX).await;
    rows(1, "the other workspace's alone").await;
    let document = org.get_body_doc(&gone).await.expect("read");
    assert!(document.is_none(), "its card's document went");
    let document = org.get_body_doc(&stays).await.expect("read");
    assert!(document.is_some(), "the other workspace's stays");
}

/// Demoted through the instance's route, an administrator of the organization is taken
/// out of what they joined as through the organization's, on the record, and keeps a
/// workspace they administer in their own right: no workspace role follows the instance.
#[tokio::test]
async fn the_instances_route_takes_back_what_was_joined_as_the_organizations_does() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let other = &*org.admin_named("other").await;
    let joined = org.workspace("Joined").await;
    let own = org.workspace("Own").await;
    org.works(other, &joined, WorkspaceRole::Member).await;
    org.works(other, &own, WorkspaceRole::Admin).await;
    assert_eq!(org.join(&joined, other).await, Joining::Joined);

    let demoted = org.set_user_admin(other, InstanceRole::User, admin).await;
    demoted.expect("no administrator of the instance any more");
    let role = org.role_in(&joined, other).await;
    assert_eq!(role, Some(WorkspaceRole::Member), "as before joining");
    let role = org.role_in(&own, other).await;
    assert_eq!(role, Some(WorkspaceRole::Admin), "in their own right");
    let was_joined = (AuditAction::OrgAdminJoined, other, "");
    let revoked = (AuditAction::OrgAdminRevoked, admin, other);
    org.says(&joined, &[was_joined, revoked]).await;
    let removed = (AuditAction::OrgAdminRemoved, org.org_id.clone());
    let newest = org.records().await.into_iter().next();
    assert_eq!(newest, Some(removed), "as the organization's route does");
}

/// A change of a board's members that was let in on what its asker was is made only if
/// they still are that when it is written: an administrator of the organization whose
/// joining was taken back meanwhile adds nobody to the board they made while joined, and
/// gives themselves nothing back. Who still is what they were changes as ever.
#[tokio::test]
async fn a_change_let_in_before_a_joining_was_taken_back_is_not_made() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let other = org.admin_named("other.admin").await;
    let owner = org.member_named("owner").await;
    let accomplice = org.member_named("accomplice").await;
    let workspace = org.workspace("Work").await;
    for user in [&owner, &accomplice] {
        org.works(user, &workspace, WorkspaceRole::Member).await;
    }
    org.join(&workspace, admin).await;
    let made = org.board(&workspace, admin).await;
    let seen = org.get_member_for_container(&made, admin).await;
    let seen = seen.expect("its admin");
    let stale = Standing {
        user_id: admin,
        workspace_role: Some(WorkspaceRole::Admin),
        member: Some(&seen),
        team_role: None,
    };
    let demoted = org.set_role(admin, OrgRole::Member, &other).await;
    assert_eq!(demoted, OrgRoleChange::Done, "taken back");
    let as_admin = |user_id: &str| member(&made, user_id, ContainerRole::Admin);
    not_found(org.add_member_asked(&as_admin(&accomplice), stale).await);
    not_found(org.change_member_asked(&as_admin(admin), stale).await);
    for user in [&accomplice, admin] {
        assert_eq!(org.role_on(&made, user).await, None, "{user}");
    }

    let theirs = org.board(&workspace, &owner).await;
    let seen = org.get_member_for_container(&theirs, &owner).await;
    let seen = seen.expect("its admin");
    let holds = Standing {
        user_id: &owner,
        workspace_role: Some(WorkspaceRole::Member),
        member: Some(&seen),
        team_role: None,
    };
    let viewer = member(&theirs, &accomplice, ContainerRole::Viewer);
    let added = org.add_member_asked(&viewer, holds).await;
    assert_eq!(added.expect("as they were"), MemberAdded::New(viewer));
}

/// Recording a cross-organization copy-out locks the organization row and atomically
/// refuses with [`StoreError::CopyOutDisabled`] once an administrator disables
/// `allow_copy_out`, writing no `ContainerCopiedOut` audit row.
#[tokio::test]
async fn record_container_copied_out_refuses_when_copy_out_is_disabled() {
    let org = Org::start().await;
    let admin = org.admin.as_str();
    let workspace = org.workspace("Source").await;
    let board = org.board(&workspace, admin).await;
    let copied_out = async || {
        let mut records = org.records().await;
        records.retain(|(action, _)| *action == AuditAction::ContainerCopiedOut);
        records
    };
    let once = [(AuditAction::ContainerCopiedOut, board.clone())];

    let recorded = org.record_container_copied_out(admin, &board).await;
    recorded.expect("copy-out succeeds while enabled");
    assert_eq!(copied_out().await, once);
    let disable = OrganizationPatch {
        allow_copy_out: Some(false),
        ..OrganizationPatch::default()
    };
    let disabled = org.update_organization(&disable, admin).await;
    disabled.expect("admin disables copy-out");
    let refused = org.record_container_copied_out(admin, &board).await;
    assert!(
        matches!(refused, Err(StoreError::CopyOutDisabled)),
        "expected CopyOutDisabled, got {refused:?}"
    );
    assert_eq!(copied_out().await, once, "no row once disabled");
}

//! API integration tests for server-owned container permissions (`S5`–`S10`):
//! - `S5` / `S6` / `S10`: `permissions`, `joinPermissions`, and `joinRole` on every
//!   container read (`getContainer` for board/wiki/journal/course/trip/diary,
//!   `getMyContainerPermissions`, `getBoardSnapshot`, and `getTrip`), plus `ETag` change on join.
//! - `S7`: `ContainerMember.effectiveRole` across direct, team-inherited, synthetic, and
//!   guest-redacted responses.
//! - `S8`: per-comment `canEdit` and `canDelete` on block comments (card, page, unit,
//!   trip note) and inline comments, verified against actual `PATCH`/`DELETE` handlers.
//! - `S9`: `WorkspaceMember.assignableRoles` across roles, self-demotion, and personal space.

mod comments;

use serde_json::json;

use crate::board_broadcasts::WorkspaceSocket;
use crate::board_snapshot::make_guest;
use crate::common::{ROOT_WORKSPACE_ID, Setup, TEST_WORKSPACE_ID, TestServer};
use crate::diaries::a_diary;
use crate::own_space::own_workspace;
use crate::steps::Steps;

/// The accounts that the steps of any test ask with.
impl Steps {
    /// Makes a new account, which asks as `who` and whose identifier has that name.
    pub(crate) async fn new_person(&mut self, ts: &TestServer, who: &str) {
        let client = ts.add_user(who).await;
        self.person(who, &client).identify(who).await;
    }

    /// As [`Self::new_person`], who is a guest of the workspace of the tests.
    pub(crate) async fn new_guest(&mut self, ts: &TestServer, who: &str) {
        self.new_person(ts, who).await;
        let guest = format!(
            "UPDATE workspace_members SET role = 'guest' WHERE user_id = '{}' \
             AND workspace_id = '{TEST_WORKSPACE_ID}'",
            self.named(who)
        );
        let set = ts.app.store().execute_unchecked(&guest).await;
        assert_eq!(set.expect("the role is set"), 1, "one guest");
    }

    /// Names the identifier of the account of `who` as they are named.
    pub(crate) async fn identify(&mut self, who: &str) {
        let id = self.client(who).me().await.id;
        self.name(who, id);
    }
}

/// Makes a new account, `who`, a guest of the root workspace.
async fn a_guest(steps: &mut Steps, ts: &TestServer, who: &str) {
    steps.new_person(ts, who).await;
    make_guest(ts, steps.named(who)).await;
}

/// The open board that an unjoined member reads: what they may do, what joining would give
/// them, the same in the three reads; and once they joined, no offer and another `ETag`.
async fn the_offer_of_an_open_board(steps: &mut Steps) {
    let asked = r#"
member: GET {root}/containers/{board} => 200 | /permissions has {"canEdit": false, "canComment": false}
  | /joinRole is "editor" | /joinPermissions has {"canEdit": true, "canComment": true,
  "canManageProperties": true, "canManageRoles": false} | now=/permissions | offered=/joinPermissions
member: GET {root}/containers/{board}/my-permissions => 200 | /joinRole is "editor" | /joinPermissions is {offered}"#;
    steps.run(asked).await;
    let snapshot = "member: GET {root}/boards/{board}/snapshot";
    let before = steps.ask(snapshot).await;
    let whole = r#"200 | /permissions is {now} | /joinRole is "editor" | /joinPermissions is {offered}
  | /board lacks permissions"#;
    steps.check(snapshot, &before, &whole.replace('\n', ""));
    assert!(
        !before.header("etag").is_empty(),
        "snapshot etag before join"
    );
    steps
        .run("member: POST {root}/containers/{board}/join => 200")
        .await;
    let after = steps.ask(snapshot).await;
    let joined = "200 | /permissions/canEdit is true | lacks joinPermissions | lacks joinRole";
    steps.check(snapshot, &after, joined);
    assert_ne!(
        after.header("etag"),
        before.header("etag"),
        "joining rotates it"
    );
    let read = "member: GET {root}/containers/{board} => 200 | /permissions/canEdit is true | lacks joinPermissions";
    steps.run(read).await;
}

/// S5, S6, S10: every container read (board, wiki, journal, course, trip) returns
/// caller-scoped `permissions` and, when open and unjoined for a workspace worker,
/// `joinPermissions` + `joinRole`.
#[tokio::test]
async fn container_reads_carry_permissions_and_join_offer_across_kinds() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    for (kind, least) in [
        ("board", "editor"),
        ("wiki", "commenter"),
        ("journal", "viewer"),
        ("course", "viewer"),
        ("trip", "editor"),
    ] {
        steps.name("kind", kind);
        steps.name("least", least);
        let asked = r#"
POST {root}/{kind}s {"visibility": "open", "minimumRole": "{least}", "title": "Open {kind}"} => 201 | made=/id
GET {root}/containers/{made} => 200 | /permissions has {"canEdit": true, "canManageRoles": true}
  | lacks joinPermissions | lacks joinRole"#;
        steps.run(asked).await;
        steps.name(kind, steps.named("made").to_owned());
    }
    the_offer_of_an_open_board(&mut steps).await;
    let asked = r#"
member: GET {root}/containers/{wiki} => 200 | /permissions/canComment is false | /joinRole is "commenter"
  | /joinPermissions has {"canEdit": false, "canComment": true}
member: GET {root}/containers/{journal} => 200 | /permissions/canEdit is false | /joinRole is "viewer"
  | /joinPermissions has {"canEdit": false, "canComment": false}
member: GET {root}/containers/{course} => 200 | /permissions/canEdit is false | /joinRole is "viewer"
  | /joinPermissions has {"canEdit": false, "canComment": false}
member: GET {root}/containers/{trip} => 200 | /joinRole is "editor" | /joinPermissions/canEdit is true
  | now=/permissions | offered=/joinPermissions
member: GET {root}/trips/{trip} => 200 | /permissions is {now} | /joinRole is "editor" | /joinPermissions is {offered}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Gives a new team called `name`, of these people, the role in the container.
async fn attach_team_role(
    steps: &mut Steps,
    name: &str,
    members: &[&str],
    container: &str,
    role: &str,
) {
    steps.name("team-name", name);
    steps.name("at", steps.named(container).to_owned());
    steps.name("role", role);
    steps
        .run(r#"POST {root}/teams {"name": "{team-name}"} => 200 | team=/id"#)
        .await;
    for who in members {
        steps.name("one", steps.named(who).to_owned());
        steps
            .run("PUT {root}/teams/{team}/members/{one} {} => 204")
            .await;
    }
    let attached = r#"PUT {root}/containers/{at}/teams/{team} {"role": "{role}"} => 204"#;
    steps.run(attached).await;
}

/// S5, S6, S10: workspace admins retain manager flags in `joinPermissions` on open
/// containers they have not joined, while private containers, guests, team members, and
/// personal-space diaries carry `permissions` with no `joinPermissions` / `joinRole`.
#[tokio::test]
async fn join_offer_handles_workspace_admins_guests_team_members_and_diaries() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    a_guest(&mut steps, &th, "guest-reader").await;
    let asked = r#"
POST {root}/wikis {"visibility": "open", "minimumRole": "commenter", "title": "Open Wiki"} => 201 | wiki=/id
POST {root}/journals {"visibility": "open", "minimumRole": "viewer", "title": "Open Journal"} => 201 | journal=/id
member: POST {root}/wikis {"visibility": "private", "title": "Member Private Wiki"} => 201 | private=/id
member: POST {root}/boards {"visibility": "open", "minimumRole": "editor", "title": "Member Open Board"} => 201
  | open=/id
GET {root}/containers/{open} => 200 | /joinRole is "editor"
  | /permissions has {"canManageRoles": true, "canDelete": true, "canEdit": false}
  | /joinPermissions has {"canEdit": true, "canManageRoles": true, "canDelete": true}
GET {root}/containers/{private} => 200 | lacks joinPermissions
  | /permissions has {"canManageRoles": true, "canEdit": false}
POST {root}/containers/{wiki}/members {"userId": "{guest-reader}", "role": "viewer"} => 200
guest-reader: GET {root}/containers/{wiki} => 200 | /permissions/canEdit is false | lacks joinPermissions"#;
    steps.run(asked).await;
    attach_team_role(&mut steps, "Readers", &["member"], "journal", "viewer").await;
    steps
        .run("member: GET {root}/containers/{journal} => 200 | lacks joinPermissions")
        .await;

    // A diary is its owner's to write and to delete; nobody shares it, gives a role in it or
    // makes it visible.
    let own = format!("/w/{}", own_workspace(&th.client).await.id);
    let diary = a_diary(&th.client, &own).await;
    steps.name(
        "diary",
        format!("{own}/containers/{}", crate::diaries::last_of(&diary)),
    );
    let asked = r#"
GET {diary} => 200 | lacks joinPermissions | /permissions has {"canEdit": true, "canDelete": true,
  "canShare": false, "canManageRoles": false, "canManageVisibility": false}
GET {diary}/my-permissions => 200 | lacks joinPermissions | has {"canEdit": true, "canDelete": true,
  "canShare": false, "canManageRoles": false, "canManageVisibility": false}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// S7: `ContainerMember.effectiveRole` resolves direct role vs team inheritance on
/// `getMembers`, `getBoardSnapshot`, `addMember`, `updateMember`, and `joinContainer`,
/// and keeps guest redaction consistent.
#[tokio::test]
async fn container_member_effective_role_resolves_direct_and_team_inheritance() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.person("admin", &th.client).identify("admin").await;
    steps.new_person(&th, "boosted").await;
    steps.new_person(&th, "team-only").await;
    steps.identify("member").await;
    make_guest(&th, steps.named("member")).await;
    let asked = r#"
POST {root}/boards {"visibility": "private", "title": "Effective Roles"} => 201 | board=/id
POST {root}/containers/{board}/members {"userId": "{boosted}", "role": "viewer"} => 200
  | has {"role": "viewer", "effectiveRole": "viewer"}
POST {root}/containers/{board}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    attach_team_role(
        &mut steps,
        "Editors",
        &["admin", "boosted"],
        "board",
        "editor",
    )
    .await;
    attach_team_role(
        &mut steps,
        "Commenters",
        &["team-only"],
        "board",
        "commenter",
    )
    .await;
    for (read, members) in [
        ("containers/{board}/members", ""),
        ("boards/{board}/snapshot", "/members "),
    ] {
        let asked = r#"GET {root}/READ => 200
  | MEMBERS some {"userId": "{admin}", "role": "admin", "inheritedRole": "editor", "effectiveRole": "admin"}
  | MEMBERS some {"userId": "{boosted}", "role": "viewer", "inheritedRole": "editor", "effectiveRole": "editor"}
  | MEMBERS some {"userId": "{team-only}", "synthetic": true, "effectiveRole": "commenter"}"#;
        steps
            .run(&asked.replace("READ", read).replace("MEMBERS ", members))
            .await;
    }
    // A guest is told the role alone, not where it comes from.
    let asked = r#"
member: GET {root}/containers/{board}/members => 200 | some {"userId": "{boosted}", "role": "editor",
  "effectiveRole": "editor", "inheritedRole": null, "synthetic": null}
  | without inheritedRole | without synthetic"#;
    steps.run(asked).await;
    assert_member_write_and_ws_parity(&th, &mut steps).await;
    th.teardown().await;
}

/// What a write of a member answers is what the list of the members and the event of the
/// workspace say; a guest's event says the role alone.
async fn assert_member_write_and_ws_parity(th: &TestServer, steps: &mut Steps) {
    const CHANGED: &str = "containerMemberChanged";
    let [admin, member, boosted, team_only] =
        ["admin", "member", "boosted", "team-only"].map(|who| steps.named(who).to_owned());
    let mut admin_ws = WorkspaceSocket::subscribe(th, &th.client, ROOT_WORKSPACE_ID, &admin).await;
    let mut guest_ws =
        WorkspaceSocket::subscribe(th, &th.client2, ROOT_WORKSPACE_ID, &member).await;

    let asked = r#"
PUT {root}/containers/{board}/members/{boosted} {"role": "commenter"} => 200 | written=/
  | has {"role": "commenter", "inheritedRole": "editor", "effectiveRole": "editor"}"#;
    let updated = steps.run(asked).await.value();
    steps
        .run("GET {root}/containers/{board}/members => 200 | holds {written}")
        .await;
    let told = admin_ws.expect(CHANGED, "/member/userId", &boosted).await;
    assert_eq!(told["member"], updated, "the event is the answer");
    let told = guest_ws.expect(CHANGED, "/member/userId", &boosted).await;
    let told = &told["member"];
    assert_eq!(told["role"], json!("editor"), "guest WS redacted role");
    assert_eq!(
        told["effectiveRole"],
        json!("editor"),
        "guest WS effectiveRole"
    );
    for hidden in ["inheritedRole", "synthetic"] {
        assert!(
            told.get(hidden).is_none(),
            "a guest's event has no {hidden}"
        );
    }

    let asked = r#"
POST {root}/containers/{board}/members {"userId": "{team-only}", "role": "viewer"} => 200 | written=/
  | has {"role": "viewer", "inheritedRole": "commenter", "effectiveRole": "commenter"}"#;
    let added = steps.run(asked).await.value();
    steps
        .run("GET {root}/containers/{board}/members => 200 | holds {written}")
        .await;
    let told = admin_ws.expect(CHANGED, "/member/userId", &team_only).await;
    assert_eq!(told["member"], added, "the event is the answer");

    let open = r#"POST {root}/boards {"visibility": "open", "minimumRole": "commenter", "title": "Join Check"} => 201
  | open=/id"#;
    steps.run(open).await;
    attach_team_role(steps, "OpenEditors", &["boosted"], "open", "editor").await;
    admin_ws.drain().await;
    let asked = r#"
boosted: POST {root}/containers/{open}/join => 200 | written=/
  | has {"role": "commenter", "inheritedRole": "editor", "effectiveRole": "editor"}"#;
    let joined = steps.run(asked).await.value();
    steps
        .run("GET {root}/containers/{open}/members => 200 | holds {written}")
        .await;
    let told = admin_ws.expect(CHANGED, "/member/userId", &boosted).await;
    assert_eq!(told["member"], joined, "the event is the answer");
}

/// S9: `WorkspaceMember.assignableRoles` reflects `may_become` and sole-admin protection
/// (`409 last_admin`) for workspace admins, clears on self-demotion, and is empty in
/// personal spaces.
#[tokio::test]
async fn workspace_members_carry_server_assignable_roles() {
    let th = Setup::native().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.person("admin", &th.client).identify("admin").await;
    steps.identify("member").await;
    a_guest(&mut steps, &th, "ws-guest").await;
    let own = own_workspace(&th.client).await.id;
    steps.name("own", format!("/w/{own}"));
    // A sole admin cannot be demoted (409 last_admin), so `member` is omitted on both
    // `getWorkspaceMembers` and unchanged-role `setWorkspaceRole`. With two admins both can
    // be. Who demotes themselves is no admin, who assigns nothing, and the other is the sole
    // one. Nobody manages the roles of a personal space.
    let asked = r#"
GET {root}/members => 200 | some {"userId": "{admin}", "assignableRoles": ["admin"]}
  | some {"userId": "{member}", "assignableRoles": ["admin", "member", "guest"]}
  | some {"userId": "{ws-guest}", "assignableRoles": ["guest"]}
PUT {root}/members/{admin} {"role": "admin"} => 200 | has {"role": "admin", "assignableRoles": ["admin"]}
PUT {root}/members/{member} {"role": "admin"} => 200 | has {"role": "admin", "assignableRoles": ["admin", "member"]}
PUT {root}/members/{admin} {"role": "admin"} => 200 | has {"role": "admin", "assignableRoles": ["admin", "member"]}
GET {root}/members => 200 | some {"userId": "{admin}", "assignableRoles": ["admin", "member"]}
  | some {"userId": "{member}", "assignableRoles": ["admin", "member"]}
PUT {root}/members/{admin} {"role": "member"} => 200 | has {"role": "member", "assignableRoles": []}
member: GET {root}/members => 200 | some {"userId": "{member}", "assignableRoles": ["admin"]}
GET {own}/members => 200 | some {"userId": "{admin}", "assignableRoles": []}"#;
    steps.run(asked).await;
    th.teardown().await;
}

/// Whether each read of `board` and `trip` says that the first user may share.
async fn assert_can_share_flags(steps: &mut Steps, want: &str) {
    steps.name("want", want);
    let asked = r"
GET {root}/containers/{board} => 200 | /permissions/canShare is {want}
GET {root}/containers/{board}/my-permissions => 200 | /canShare is {want}
GET {root}/boards/{board}/snapshot => 200 | /permissions/canShare is {want}
GET {root}/trips/{trip} => 200 | /permissions/canShare is {want}";
    steps.run(asked).await;
}

/// Deliverable 7 (`#398`): joining an open container upgrades direct or team-inherited viewers
/// below `minimumRole`, and `canShare` folds both organization `publicLinks` and server
/// `allow_public_links` across `getContainer`, `getMyContainerPermissions`, `getBoardSnapshot`,
/// and `getTrip`.
#[tokio::test]
async fn join_offer_upgrades_lower_roles_and_can_share_respects_public_links_switches() {
    let th = Setup::local_mode().start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    steps.identify("member").await;
    steps.new_person(&th, "team-viewer").await;
    let asked = r#"
POST {root}/boards {"visibility": "open", "minimumRole": "editor", "title": "Upgrade Board"} => 201 | board=/id
POST {root}/trips {"visibility": "open", "minimumRole": "editor", "title": "Upgrade Trip"} => 201 | trip=/id
POST {root}/containers/{board}/members {"userId": "{member}", "role": "viewer"} => 200"#;
    steps.run(asked).await;
    attach_team_role(
        &mut steps,
        "Open Viewers",
        &["team-viewer"],
        "board",
        "viewer",
    )
    .await;
    for viewer in ["member", "team-viewer"] {
        let asked = r#"
WHO: GET {root}/containers/{board} => 200 | /permissions/canEdit is false | /joinRole is "editor"
  | /joinPermissions/canEdit is true
WHO: GET {root}/boards/{board}/snapshot => 200 | /joinRole is "editor" | /joinPermissions/canEdit is true
WHO: POST {root}/containers/{board}/join => 200
WHO: GET {root}/containers/{board} => 200 | /permissions/canEdit is true | lacks joinRole
"#;
        steps.run(&asked.replace("WHO", viewer)).await;
    }

    // Disabling organization `publicLinks` clears `canShare` on every permission read.
    assert_can_share_flags(&mut steps, "true").await;
    steps.name("org", crate::org_admin::org_of(&th).await);
    steps
        .run(r#"PATCH /org/{org} {"publicLinks": false} => 200"#)
        .await;
    assert_can_share_flags(&mut steps, "false").await;
    th.teardown().await;
}

/// Server `allow_public_links = false` clears `canShare` even when the organization
/// enables public links.
#[tokio::test]
async fn server_public_links_disabled_clears_can_share_across_container_reads() {
    let setup = Setup::native().configure(|config| config.allow_public_links = false);
    let th = setup.start().await.init_basic().await;
    let mut steps = Steps::of(&th);
    let asked = r#"
POST {root}/boards {"visibility": "private", "title": "Server Off Board"} => 201 | board=/id
POST {root}/trips {"visibility": "private", "title": "Server Off Trip"} => 201 | trip=/id"#;
    steps.run(asked).await;
    assert_can_share_flags(&mut steps, "false").await;
    th.teardown().await;
}

//! An account leaving an organization at its own asking: nothing of it is left there,
//! what it wrote and the organization's word of who made it stay, what stands in the way
//! changes nothing, and of two administrators who leave at once one stays.

use fvoci_model::{
    AuditAction, AuditRecord, AuditRecordActor, BlockType, CompletionChange, Container,
    ContainerKind, ContainerRole, ContainerVisibility, CourseLimits, FavoriteKind,
    LastPositionChange, NewCourseExam, NewUnit, NewUnitNote, NewUnitReview, OrgRole, Subscription,
    UnitNoteKind, UnitProgressChange, UserOrganization, ValidatedMyExamScore, Workspace,
    WorkspaceRole, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{
    AuditPlace, Departure, DepartureRefused, FavoriteAdded, Joining, LeftFrom, MemberRemoval,
    NewLink, Paging, RemovalRefused, Store, StoreError, StoredFavorite, Tenant, VisibilityVersion,
};

use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::lock_gate::{Gate, ended};
use crate::rows::{member, new_block, save_members, users};

/// A time in milliseconds that the tests count from.
const T0: i64 = 1_800_000_000_000;

/// Every record, on one page.
const EVERY: Paging = Paging {
    page: 0,
    per_page: std::num::NonZeroU32::new(1000).expect("a page size"),
};

/// The tables that hold who is where, and what they follow, counted together: what a
/// refused leaving leaves as it was.
const PLACES: [&str; 9] = [
    "organization_members",
    "workspace_members",
    "container_members",
    "team_members",
    "subscriptions",
    "reactions",
    "favorites",
    "invitations",
    "audit_log",
];

/// A private container of the workspace whose admin is `user_id`.
async fn container_of(
    store: &Store,
    kind: ContainerKind,
    workspace_id: &str,
    user_id: &str,
) -> String {
    let mut container = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind,
        title: "a container".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container_with_admin(&mut container, user_id);
    stored.await.expect("the container is stored");
    container.id
}

/// A private board of the workspace whose admin is `user_id`, with a card they wrote.
async fn board_of(store: &Store, workspace_id: &str, user_id: &str) -> (String, String) {
    let board = container_of(store, ContainerKind::Board, workspace_id, user_id).await;
    let mut card = new_block(&board, "", BlockType::Card);
    let stored = store.insert_block(&mut card, user_id).await;
    stored.expect("the card is stored");
    (board, card.id)
}

/// Creates a course with one unit and records a completed progress row for `learner`.
async fn course_with_progress(
    store: &Store,
    workspace_id: &str,
    owner: &str,
    learner: &str,
    position: &str,
) {
    let course = container_of(store, ContainerKind::Course, workspace_id, owner).await;
    let course = course.as_str();
    if learner != owner {
        save_members(store, &[member(course, learner, ContainerRole::Viewer)]).await;
    }
    let unit = NewUnit {
        title: "unit 1".to_owned(),
        ..NewUnit::default()
    };
    let unit = store.create_unit(course, &unit, CourseLimits::DEFAULT, owner);
    let unit = unit.await.expect("unit stored").first.id;
    let progress = UnitProgressChange {
        completion: CompletionChange::Complete,
        last_position: LastPositionChange::Set(position.to_owned()),
    };
    let stored = store.upsert_unit_progress(course, &unit, learner, &progress);
    stored.await.expect("progress stored");
    let exam = NewCourseExam {
        title: "leaving exam".to_owned(),
        exam_date: None,
        max_score: 100.0,
        ..NewCourseExam::default()
    };
    let exam = exam.check_request().expect("valid exam");
    let exam = store.create_course_exam(course, &exam).await;
    let exam = exam.expect("exam stored").id;
    let mark = ValidatedMyExamScore {
        score: 91.0,
        note: position.to_owned(),
    };
    let stored = store.upsert_my_exam_score(course, &exam, learner, &mark);
    stored.await.expect("exam score stored");
    let review = NewUnitReview {
        scheduled_date: "2026-11-26".to_owned(),
        interval_days: 7,
    };
    let stored = store.schedule_unit_review(course, &unit, learner, &review, None);
    stored.await.expect("review stored");
    let note = NewUnitNote {
        kind: UnitNoteKind::Review,
        content: position.to_owned(),
    };
    let stored = store.create_unit_note(course, &unit, learner, &note).await;
    stored.expect("note stored");
}

/// The user follows the card.
async fn follow(store: &Store, block_id: &str, user_id: &str) {
    let subscription = Subscription {
        block_type: BlockType::Card,
        block_id: block_id.to_owned(),
        user_id: user_id.to_owned(),
        notified_at: 0,
        created_at: 0,
        deleted_at: None,
    };
    let followed = store.create_subscription(subscription).await;
    followed.expect("followed");
}

/// Puts the star of `user_id` on the container `target_id` of the workspace.
async fn star(store: &Store, workspace_id: &str, user_id: &str, target_id: &str) {
    let favorite = StoredFavorite {
        target_id: target_id.to_owned(),
        kind: FavoriteKind::Container,
    };
    let starred = store.add_favorite(workspace_id, user_id, &favorite, T0);
    let starred = starred.await.expect("the star is put on");
    assert_eq!(starred, FavoriteAdded::Added, "{user_id}: {target_id}");
}

/// A link into the workspace made by `user_id`, under the digest.
async fn link_by(store: &Store, workspace_id: &str, user_id: &str, digest: &str) {
    let link = NewLink {
        workspace_id,
        guest_of: None,
        token_hash: digest,
        created_by: user_id,
        now: T0,
        expires_at: i64::MAX,
        max_uses: None,
        mailed: None,
    };
    let made = store.create_invitation(&link).await;
    made.expect("the link is made");
}

/// Changes the row of the user, past the routes.
async fn set_user(test: &TestStore, user_id: &str, change: &str) {
    run(
        test,
        format!("UPDATE users SET {change} WHERE id = '{user_id}'"),
    )
    .await;
}

/// Gives the user a stored password hash, so [`Store::leave_organization`] does not
/// refuse them as a passwordless SSO-only account.
async fn give_password(test: &TestStore, user_id: &str) {
    set_user(test, user_id, "password_hash = '$argon2id$stub'").await;
}

/// Makes the user an administrator of the instance, past the routes.
async fn administers_the_instance(test: &TestStore, user_id: &str) {
    set_user(test, user_id, "is_admin = true").await;
}

/// Makes the user what `role` says in the test's organization, past the routes.
async fn set_org_role(test: &TestStore, user_id: &str, role: OrgRole) {
    let (role, org_id) = (role.as_str(), &test.org_id);
    let set = format!(
        "UPDATE organization_members SET role = '{role}' WHERE user_id = '{user_id}' \
         AND org_id = '{org_id}'"
    );
    run(test, set).await;
}

/// How many rows of the organization `org_id` name the user, in each table where a
/// person has a place, as `table: count`; a table without any is left out.
async fn places_of(test: &TestStore, org_id: &str, user_id: &str) -> Vec<String> {
    let workspaces = format!("SELECT id FROM workspaces WHERE org_id = '{org_id}'");
    let boards = format!("SELECT id FROM containers WHERE workspace_id IN ({workspaces})");
    let in_workspaces = format!("workspace_id IN ({workspaces})");
    let in_boards = format!("container_id IN ({boards})");
    let on_blocks = format!("block_id IN (SELECT id FROM blocks WHERE {in_boards})");
    let in_teams = format!("team_id IN (SELECT id FROM teams WHERE {in_workspaces})");
    let system = test.system();
    let mut places = Vec::new();
    for (table, place) in [
        ("organization_members", &format!("org_id = '{org_id}'")),
        ("workspace_members", &in_workspaces),
        ("container_members", &in_boards),
        ("team_members", &in_teams),
        ("subscriptions", &on_blocks),
        ("reactions", &on_blocks),
        ("favorites", &in_workspaces),
        ("unit_progress", &in_boards),
        ("exam_scores", &in_boards),
        ("unit_reviews", &in_boards),
        ("unit_notes", &in_boards),
    ] {
        let of_theirs = format!("SELECT user_id::text FROM {table} WHERE {place}");
        let mut of_theirs = read(&system, of_theirs).await;
        of_theirs.retain(|named| named == user_id);
        if !of_theirs.is_empty() {
            places.push(format!("{table}: {}", of_theirs.len()));
        }
    }
    places
}

/// No place at all.
const NOWHERE: [&str; 0] = [];

/// How many rows each table of [`PLACES`] has, in every organization, and which reads the
/// organization has seen.
async fn state(test: &TestStore) -> (Vec<i64>, VisibilityVersion) {
    let system = test.system();
    let mut counted = Vec::new();
    for table in PLACES {
        counted.push(system.count_rows(table).await.expect("counted"));
    }
    (counted, test.visibility_version().await)
}

/// The text of one cell, read past the wall.
async fn one(test: &TestStore, query: &str) -> String {
    let found = read(&test.system(), query).await;
    found.into_iter().next().unwrap_or_default()
}

/// The user's own space, an organization.
async fn own_space(test: &TestStore, user_id: &str) -> (String, Store) {
    let space = format!("SELECT id::text FROM organizations WHERE owner_id = '{user_id}'");
    let space = one(test, &space).await;
    let store = test.for_org(&space).expect("an organization");
    (space, store)
}

/// The leaver of [`placed_everywhere`], what they have in the organization, and its
/// founder.
struct Placed {
    founder: String,
    leaver: String,
    /// A workspace the leaver is in as the organization's administrator alone.
    joined: String,
    /// A board the leaver alone administers, and a card of it they wrote.
    theirs: String,
    their_card: String,
    /// A board of the founder's.
    founders: String,
}

/// An administrator of the organization beside its founder, who made it, with a place
/// of every kind there: a board of theirs with a card they wrote and follow, a card of
/// the founder's followed without a role on its board, as a page of an open wiki is, a
/// team, a workspace joined as the organization's administrator, and two links they
/// made, one used.
async fn placed_everywhere(test: &TestStore) -> Placed {
    let [founder, leaver] = users(test, ["founder", "leaver"]).await;
    let workspace = test.workspace_id.as_str();
    set_org_role(test, &leaver, OrgRole::Admin).await;
    let org = &test.org_id;
    let made = format!("UPDATE organizations SET created_by = '{leaver}' WHERE id = '{org}'");
    run(test, made).await;
    let (theirs, their_card) = board_of(test, workspace, &leaver).await;
    let (founders, founders_card) = board_of(test, workspace, &founder).await;
    // Each stars both boards: the leaver's stars go with them, the founder's stay.
    for user_id in [&leaver, &founder] {
        for board in [&theirs, &founders] {
            star(test, workspace, user_id, board).await;
        }
    }
    follow(test, &their_card, &leaver).await;
    follow(test, &founders_card, &leaver).await;
    let emoji = "👍".parse().expect("an emoji");
    let reacted = test.add_reaction(&founders_card, &leaver, &emoji).await;
    reacted.expect("reacted");
    course_with_progress(test, workspace, &founder, &leaver, "org-pos").await;
    let team = test.create_team(workspace, "Design", &founder).await;
    let team = team.expect("a team");
    let added = test.add_team_member(workspace, &team, &leaver, &founder);
    added.await.expect("in the team");
    let joined = common::workspace(test).await;
    let joining = test.join_workspace_as_org_admin(&joined, &leaver).await;
    let joining = joining.expect("joined");
    assert_eq!(joining, Joining::Joined, "as the organization's admin");
    link_by(test, workspace, &leaver, "unused-link").await;
    link_by(test, workspace, &leaver, "used-link").await;
    let used = "UPDATE invitations SET uses = 1 WHERE token_hash = 'used-link'";
    run(test, used).await;
    Placed {
        founder,
        leaver,
        joined,
        theirs,
        their_card,
        founders,
    }
}

/// What goes and what stays of the leaver of [`placed_everywhere`] who `left`. Everything
/// goes from both workspaces, the board they alone administered to the founder; the link
/// they made that was used, what they wrote, the organization's word of who made it, and
/// the founder's board stay.
async fn what_goes_and_stays(test: &TestStore, placed: &Placed, left: &LeftFrom) {
    let (founder, leaver) = (&placed.founder, &placed.leaver);
    let mut workspaces = [&test.workspace_id, &placed.joined];
    workspaces.sort_unstable();
    let from: Vec<&String> = left.left.iter().collect();
    assert_eq!(from, workspaces, "the joined workspace is left too");
    let handed = left.handed_over.iter();
    let handed = handed.map(|passed| (&passed.container_id, &passed.heir_id));
    let handed: Vec<_> = handed.collect();
    assert_eq!(handed, [(&placed.theirs, founder)], "their board");
    let still_in = places_of(test, &test.org_id, leaver).await;
    assert_eq!(still_in, NOWHERE, "no place is left");

    let links = format!("SELECT token_hash FROM invitations WHERE created_by = '{leaver}'");
    let links = read(&test.system(), links).await;
    assert_eq!(links, ["used-link"], "the unused link goes");
    let (org, card) = (&test.org_id, &placed.their_card);
    for (query, expected, what) in [
        (
            format!("SELECT created_by::text FROM blocks WHERE id = '{card}'"),
            leaver.as_str(),
            "what they wrote stays theirs",
        ),
        (
            format!("SELECT created_by::text FROM organizations WHERE id = '{org}'"),
            leaver,
            "the organization is still of their making",
        ),
        (
            format!(
                "SELECT role FROM container_members \
                 WHERE container_id = '{}' AND user_id = '{founder}'",
                placed.founders
            ),
            "admin",
            "a board of somebody else's is as it was",
        ),
    ] {
        assert_eq!(one(test, &query).await, expected, "{what}");
    }
    let workspace = &test.workspace_id;
    let stars = format!("SELECT user_id::text FROM favorites WHERE workspace_id = '{workspace}'");
    let stars = read(&test.system(), stars).await;
    assert_eq!(stars, [founder.as_str(); 2], "the founder's stars alone");
}

/// The one record of the action in the place, which `actor` did.
async fn record_of(
    test: &TestStore,
    place: AuditPlace<'_>,
    action: AuditAction,
    actor: &str,
) -> AuditRecord {
    let mut records = test.audit_records(place, EVERY).await.expect("read");
    records.retain(|record| record.action == action);
    assert!(!records.is_empty(), "{action:?} is recorded");
    let record = records.remove(0);
    assert!(
        matches!(&record.actor, AuditRecordActor::Person(person) if person.id == actor),
        "{action:?}: {:?}",
        record.actor
    );
    record
}

/// A member who leaves has no place, role, team, joining, follow or unused link left in
/// the organization, and keeps those of another; what it wrote stays, a board it alone
/// administered passes on, a used link it made stays, and the organization still has it
/// as its maker. The organization's reads alone are asked anew.
#[tokio::test]
async fn whoever_leaves_has_nothing_left_in_the_organization_but_what_they_wrote() {
    let test = common::setup().await;
    let placed = placed_everywhere(&test).await;
    let leaver = &placed.leaver;
    give_password(&test, leaver).await;
    // Another organization the leaver is in: their own space.
    let (other, elsewhere) = own_space(&test, leaver).await;
    let other_ws = common::own_workspace(&test, leaver).await;
    course_with_progress(&elsewhere, &other_ws, leaver, leaver, "own-pos").await;
    let [here, there] = [&test.store, &elsewhere].map(Store::visibility_version);
    let (here, there) = (here.await, there.await);
    let theirs_here = places_of(&test, &test.org_id, leaver).await;
    assert_eq!(theirs_here.len(), 11, "a place of each: {theirs_here:?}");
    let theirs_elsewhere = places_of(&test, &other, leaver).await;
    assert_ne!(theirs_elsewhere, NOWHERE);

    let left = match test.leave_organization(leaver).await.expect("asked") {
        Departure::Left(left) => left,
        other => panic!("the leaver leaves: {other:?}"),
    };
    assert_eq!((&left.removed, left.kept_for_newcomer), (&None, false));
    what_goes_and_stays(&test, &placed, &left).await;
    let kept = places_of(&test, &other, leaver).await;
    assert_eq!(kept, theirs_elsewhere, "another organization keeps them");
    let joined = AuditPlace::Workspace(&placed.joined);
    record_of(&test, joined, AuditAction::OrgAdminLeft, leaver).await;
    assert_ne!(test.visibility_version().await, here, "asked anew");
    assert_eq!(elsewhere.visibility_version().await, there, "not these");
}

/// Whether the user administers the instance, past the routes.
async fn runs_the_instance(test: &TestStore, user_id: &str) -> bool {
    let is_admin = format!("SELECT is_admin::text FROM users WHERE id = '{user_id}'");
    one(test, &is_admin).await == "true"
}

/// An administrator of the instance's own organization, who administers the instance as
/// one, leaves it and administers the instance no more; its founder still does. A
/// workspace they were the only administrator of is told as one without any.
#[tokio::test]
async fn who_leaves_the_instances_organization_administers_the_instance_no_more() {
    let test = common::setup().await;
    let [founder, leaver] = users(&test, ["founder", "leaver"]).await;
    give_password(&test, &leaver).await;
    set_org_role(&test, &leaver, OrgRole::Admin).await;
    administers_the_instance(&test, &leaver).await;
    let theirs = common::workspace(&test).await;
    let alone = test.add_workspace_member(&theirs, &leaver, WorkspaceRole::Admin);
    alone.await.expect("they administer a workspace alone");

    let left = match test.leave_organization(&leaver).await.expect("asked") {
        Departure::Left(left) => left,
        other => panic!("the leaver leaves: {other:?}"),
    };
    assert!(!runs_the_instance(&test, &leaver).await, "who left");
    assert!(runs_the_instance(&test, &founder).await, "still does");
    assert_eq!(left.workspaces_without_administrator, [theirs]);
}

/// Somebody who runs the server from outside the organization, so that nobody in it is
/// the instance's only administrator.
async fn operator(test: &TestStore) {
    let operator = common::user(&test.scoped(Tenant::Unset), "operator").await;
    administers_the_instance(test, &operator).await;
}

/// The instance's only administrator does not leave its own organization, the only
/// administrator of one that has other people does not leave it, nor its only person,
/// whatever they are in it: nothing changes. The instance comes first, as a refused
/// deletion is told, and then the organization's administrator.
#[tokio::test]
async fn what_stands_in_the_way_of_leaving_changes_nothing() {
    let test = common::setup().await;
    let founder = common::user(&test, "founder").await;
    give_password(&test, &founder).await;
    let refused = async |why: DepartureRefused, who: &str| {
        let before = state(&test).await;
        let departure = test.leave_organization(&founder).await.expect("asked");
        assert_eq!(departure, Departure::Refused(why), "{who}");
        assert_eq!(state(&test).await, before, "{who}: nothing changes");
    };
    let last = DepartureRefused::LastInstanceAdmin;
    refused(last, "the instance's administrator, alone").await;
    let colleague = common::user(&test, "colleague").await;
    give_password(&test, &colleague).await;
    refused(last, "the instance's administrator").await;
    operator(&test).await;
    let sole = DepartureRefused::SoleAdmin;
    refused(sole, "the only administrator").await;
    let left = test.leave_organization(&colleague).await.expect("asked");
    assert!(matches!(left, Departure::Left(_)), "{left:?}");
    refused(DepartureRefused::Alone, "the only person, its admin").await;
    set_org_role(&test, &founder, OrgRole::Member).await;
    refused(DepartureRefused::Alone, "the only person, a member").await;
}

/// Two administrators of an organization with another member in it, neither of them the
/// instance's only administrator: what is asked is the organization's.
async fn two_administrators(test: &TestStore) -> [String; 2] {
    let [first, second, _] = users(test, ["first", "second", "member"]).await;
    for user_id in [&first, &second] {
        give_password(test, user_id).await;
    }
    set_org_role(test, &second, OrgRole::Admin).await;
    operator(test).await;
    [first, second]
}

/// What `first` and `second` came to at once: the first is stopped as it takes `going` out
/// of the organization, the second is started, on a store it is given, and seen to wait
/// for the first, and then the first goes on. The organization keeps one administrator.
async fn in_turn<A, B, F>(
    test: &TestStore,
    going: &str,
    first: impl Future<Output = Result<A, StoreError>> + Send + 'static,
    second: impl FnOnce(Store) -> F,
) -> (A, B)
where
    A: Send + 'static,
    B: Send + 'static,
    F: Future<Output = Result<B, StoreError>> + Send + 'static,
{
    let goes = format!("OLD.user_id = '{going}'");
    let mut gate = Gate::before(test, "DELETE", "organization_members", &goes).await;
    let second = second(gate.second_store(test).await);
    let first = tokio::spawn(first);
    let held = gate.stopped(&first).await;
    let second = tokio::spawn(second);
    gate.waits_for(held, &second).await;
    gate.open().await;
    let ended = (ended(first).await, ended(second).await);
    let (org, admin) = (&test.org_id, OrgRole::Admin.as_str());
    let admins = format!(
        "SELECT user_id::text FROM organization_members \
         WHERE org_id = '{org}' AND role = '{admin}'"
    );
    assert_eq!(read(test, admins).await.len(), 1, "it keeps one");
    (ended.0.expect("asked"), ended.1.expect("asked"))
}

/// Of two administrators who leave an organization that has other people in it at
/// once, one leaves and the other, asked once the first is out, is its only
/// administrator and stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_administrators_who_leave_at_once_one_stays() {
    let test = common::setup().await;
    let [first, second] = two_administrators(&test).await;
    let (store, who) = (test.store.clone(), first.clone());
    let leaving = async move { store.leave_organization(&who).await };
    let (left, stayed) = in_turn(&test, &first, leaving, |store| async move {
        store.leave_organization(&second).await
    })
    .await;
    assert!(matches!(left, Departure::Left(_)), "the first leaves");
    let sole = Departure::Refused(DepartureRefused::SoleAdmin);
    assert_eq!(stayed, sole, "its only one once the first is out");
}

/// Two administrators concurrently removing each other serialize under the organization
/// lock: the first commits and the second sees it is no longer an administrator, so the
/// organization never drops to zero administrators.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_administrators_who_remove_each_other_at_once_one_stays() {
    let test = common::setup().await;
    let [first, second] = two_administrators(&test).await;
    let (store, who, by) = (test.store.clone(), second.clone(), first.clone());
    let removing = async move { store.remove_org_member(&who, &by).await };
    let by = second.clone();
    let (removed, refused) = in_turn(&test, &second, removing, |store| async move {
        store.remove_org_member(&first, &by).await
    })
    .await;
    assert!(matches!(removed, MemberRemoval::Removed(_)), "{removed:?}");
    assert_eq!(refused, MemberRemoval::NotAnAdmin, "an admin no longer");
}

/// Removing the second administrator while the first simultaneously leaves serializes
/// under the organization lock so the leave is refused with `SoleAdmin`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_remove_and_leave_serialize_so_one_admin_stays() {
    let test = common::setup().await;
    let [first, second] = two_administrators(&test).await;
    let (store, who, by) = (test.store.clone(), second.clone(), first.clone());
    let removing = async move { store.remove_org_member(&who, &by).await };
    let (removed, stayed) = in_turn(&test, &second, removing, |store| async move {
        store.leave_organization(&first).await
    })
    .await;
    assert!(matches!(removed, MemberRemoval::Removed(_)), "{removed:?}");
    let sole = Departure::Refused(DepartureRefused::SoleAdmin);
    assert_eq!(stayed, sole);
}

/// Somebody outside the organization, and a guest of its workspace, who is no member of it.
async fn outsiders(test: &TestStore) -> [String; 2] {
    let [stranger, guest] = users(&test.scoped(Tenant::Unset), ["stranger", "guest"]).await;
    let let_in = test.add_workspace_member(&test.workspace_id, &guest, WorkspaceRole::Guest);
    let_in.await.expect("a guest");
    [stranger, guest]
}

/// Who is no member of the organization has nothing to leave, a guest of one of its
/// workspaces neither, and nobody leaves an own space: nothing changes.
#[tokio::test]
async fn nobody_leaves_what_they_are_no_member_of() {
    let test = common::setup().await;
    common::user(&test, "founder").await;
    let [stranger, guest] = outsiders(&test).await;
    let (_, space) = own_space(&test, &stranger).await;
    let before = state(&test).await;
    let here = &test.store;
    for (store, who) in [(here, &stranger), (here, &guest), (&space, &stranger)] {
        let answer = store.leave_organization(who).await.expect("asked");
        assert_eq!(answer, Departure::NotAMember);
    }
    assert_eq!(state(&test).await, before, "nothing changes");
}

/// An account without a password cannot leave on its own (`PasswordRequired`, asked
/// right after membership so it precedes standing refusals, changing nothing), while
/// an administrator can still remove that passwordless account.
#[tokio::test]
async fn an_account_without_a_password_cannot_leave_but_can_be_removed() {
    let test = common::setup().await;
    // The founder is also the sole and last instance admin: PasswordRequired is checked
    // before standing refusals, and after NotAMember (`nobody_leaves_what_...`, whose
    // stranger has no password either).
    let [founder, sso_only] = users(&test, ["founder", "sso_only"]).await;
    let before = state(&test).await;
    for who in [&founder, &sso_only] {
        let refused = test.leave_organization(who).await.expect("asked");
        let expected = Departure::Refused(DepartureRefused::PasswordRequired);
        assert_eq!(refused, expected);
        assert_eq!(state(&test).await, before, "nothing changes");
    }
    let removed = test.remove_org_member(&sso_only, &founder).await;
    let removed = removed.expect("asked");
    assert!(matches!(removed, MemberRemoval::Removed(_)), "{removed:?}");
    assert_eq!(places_of(&test, &test.org_id, &sso_only).await, NOWHERE);
}

/// An administrator removes another member (including an admin of the instance's org):
/// every place, role, team, joining, follow and unused link goes, sole-admin boards
/// pass on under the removing admin as actor, joinings record `OrgAdminRevoked`, the
/// org audit log records `OrgMemberRemoved`, `is_admin` is cleared on the instance org,
/// and only this organization's visibility advances.
#[tokio::test]
async fn an_administrator_removes_a_member_completely_and_records_audit() {
    let test = common::setup().await;
    let placed = placed_everywhere(&test).await;
    let (founder, leaver) = (&placed.founder, &placed.leaver);
    administers_the_instance(&test, leaver).await;
    let (other, elsewhere) = own_space(&test, leaver).await;
    let [here, there] = [&test.store, &elsewhere].map(Store::visibility_version);
    let (here, there) = (here.await, there.await);
    let theirs_elsewhere = places_of(&test, &other, leaver).await;

    let removed = test.remove_org_member(leaver, founder).await;
    let left = match removed.expect("asked") {
        MemberRemoval::Removed(left) => left,
        other => panic!("removed: {other:?}"),
    };
    what_goes_and_stays(&test, &placed, &left).await;
    assert!(!runs_the_instance(&test, leaver).await, "is_admin cleared");
    assert!(runs_the_instance(&test, founder).await, "founder stays");
    assert_eq!(places_of(&test, &other, leaver).await, theirs_elsewhere);
    assert_ne!(test.visibility_version().await, here, "it advances");
    assert_eq!(elsewhere.visibility_version().await, there, "untouched");

    // `OrgAdminRevoked` in the joined workspace, `AddedToContainer` in the root workspace
    // for the handed-over board, and `OrgMemberRemoved` in the organization's audit log.
    let joined = AuditPlace::Workspace(&placed.joined);
    let revoked = record_of(&test, joined, AuditAction::OrgAdminRevoked, founder).await;
    let root = AuditPlace::Workspace(&test.workspace_id);
    let handover = record_of(&test, root, AuditAction::AddedToContainer, founder).await;
    assert_eq!(handover.target_id, placed.theirs, "the handed-over board");
    let org = AuditPlace::Organization;
    let gone = record_of(&test, org, AuditAction::OrgMemberRemoved, founder).await;
    assert_eq!(gone.target_id, test.org_id, "targets the organization");
    for record in [revoked, gone] {
        let subject = record.subject.as_ref().map(|subject| &subject.id);
        assert_eq!(subject, Some(leaver), "names the removed member");
    }
}

/// Self-removal, non-admin callers, own spaces, non-members, and standing guardrails
/// (`LastInstanceAdmin`, `SoleAdmin`) all refuse without changing anything.
#[tokio::test]
async fn remove_org_member_refuses_self_non_admin_non_member_and_guardrails() {
    let test = common::setup().await;
    let [founder, member] = users(&test, ["founder", "member"]).await;
    let [stranger, guest] = outsiders(&test).await;
    let (_, space) = own_space(&test, &founder).await;
    let refused = async |store: &Store, who: &str, by: &str, expected: MemberRemoval| {
        let before = state(&test).await;
        let removal = store.remove_org_member(who, by).await.expect("asked");
        assert_eq!(removal, expected);
        assert_eq!(state(&test).await, before, "{expected:?}: no change");
    };
    let here = &test.store;
    refused(here, &founder, &founder, MemberRemoval::CannotRemoveSelf).await;
    refused(here, &founder, &member, MemberRemoval::NotAnAdmin).await;
    refused(here, &stranger, &founder, MemberRemoval::NotAMember).await;
    refused(here, &guest, &founder, MemberRemoval::NotAMember).await;
    refused(&space, &founder, &founder, MemberRemoval::NotAnAdmin).await;

    // Standing guardrails: if an admin whose account is pending deletion tries to
    // remove the sole remaining active admin, LastInstanceAdmin then SoleAdmin hold.
    set_org_role(&test, &member, OrgRole::Admin).await;
    administers_the_instance(&test, &member).await;
    set_user(&test, &founder, &format!("deleted_at = {}", time_sql(T0))).await;
    let last = MemberRemoval::Refused(RemovalRefused::LastInstanceAdmin);
    refused(here, &member, &founder, last).await;
    operator(&test).await;
    let sole = MemberRemoval::Refused(RemovalRefused::SoleAdmin);
    refused(here, &member, &founder, sole).await;
}

/// `organizations_of_user` returns shared organizations oldest-first with real name and
/// role, including organizations where the user has zero workspaces left, while
/// excluding personal spaces, guest-only organizations, deleted organizations, and
/// system organizations.
#[tokio::test]
async fn organizations_of_user_lists_shared_orgs_including_zero_workspace_orgs() {
    let test = common::setup().await;
    let [founder, member] = users(&test, ["founder", "member"]).await;
    let [_, guest] = outsiders(&test).await;
    let lists = async |user_id: &str, expected: &[(&str, &str, OrgRole)]| {
        let listed = test.organizations_of_user(user_id).await;
        let expected = expected.iter().map(|&(id, name, role)| UserOrganization {
            id: id.to_owned(),
            name: name.to_owned(),
            role,
        });
        assert_eq!(listed.expect("listed"), expected.collect::<Vec<_>>());
    };
    // Rename the first shared org to confirm real org name is returned, and take the member
    // out of all its workspaces, keeping organization_members.
    let first = test.org_id.as_str();
    let named = format!("UPDATE organizations SET name = 'First Org' WHERE id = '{first}'");
    run(&test, named).await;
    let out = format!("DELETE FROM workspace_members WHERE user_id = '{member}'");
    run(&test, out).await;
    lists(&founder, &[(first, "First Org", OrgRole::Admin)]).await;
    lists(&member, &[(first, "First Org", OrgRole::Member)]).await;
    lists(&guest, &[]).await;

    // Multi-org ordering (oldest first) and exclusion of deleted orgs.
    let mut made = Vec::new();
    for (name, role, at) in [("Second Org", "member", 2), ("Deleted Org", "admin", 3)] {
        let workspace = Workspace {
            id: new_id(),
            ..Workspace::default()
        };
        let org = test.create_organization(name, &workspace).await;
        let org = org.expect("another organization");
        let at = time_sql(at);
        let joins = format!(
            "INSERT INTO organization_members (org_id, user_id, role, created_at) \
             VALUES ('{org}', '{founder}', '{role}', {at})"
        );
        run(&test.for_org(&org).expect("org"), joins).await;
        made.push(org);
    }
    let (at, deleted) = (time_sql(T0), &made[1]);
    let delete = format!("UPDATE organizations SET deleted_at = {at} WHERE id = '{deleted}'");
    run(&test.system(), delete).await;
    let first = (first, "First Org", OrgRole::Admin);
    let second = (made[0].as_str(), "Second Org", OrgRole::Member);
    lists(&founder, &[first, second]).await;
}

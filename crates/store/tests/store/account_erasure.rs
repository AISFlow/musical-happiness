//! Erasing an account: nothing of the person is left, what they wrote and the records
//! about them stay, nothing is left without somebody to run it, an organization that
//! has nobody else goes with it, and an erasing that was cut off is taken up again.

use std::collections::BTreeMap;

use fvoci_model::{
    AttendanceStatus, AuditAction, AuditRecordActor, BlockType, Category, CompletionChange,
    Container, ContainerKind, ContainerRole, ContainerVisibility, CourseLimits, Credential,
    LastPositionChange, NameShown, NewCourseExam, NewCourseMeeting, NewUnit, NewUnitNote,
    NewUnitReview, OrgRole, PersonName, Session, Title, UnitNoteKind, UnitProgressChange, User,
    ValidatedMyExamScore, WorkspaceRole, new_id,
};
use fvoci_store::testing::{millis_sql, time_sql};
use fvoci_store::{
    AuditPlace, DeletionAsking, Erasing, ErasureEnd, ErasureStart, Identity, LeftFrom, Looking,
    NewLink, Paging, Reach, Sight, Store, Tenant,
};

use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::{member, new_block, save_members, users};

/// A time in milliseconds that the tests count from.
pub(crate) const T0: i64 = 1_800_000_000_000;

/// No column, and nobody.
pub(crate) const NOBODY: [String; 0] = [];

/// Every record, on one page.
const EVERY: Paging = Paging {
    page: 0,
    per_page: std::num::NonZeroU32::new(1000).expect("a page size"),
};

/// The wait the tests ask for.
pub(crate) const WAIT: i64 = 30 * 24 * 60 * 60 * 1000;

/// What is the person's of the account [`person`] makes: none of it is anywhere once
/// the account is erased.
const OF_THE_PERSON: [&str; 16] = [
    "leaver-shelf",
    "Leaver-First",
    "Leaver-Last",
    "Leaver-Latin-First",
    "Leaver-Latin-Last",
    "kr_patent_attorney",
    "kr_korean_medicine_doctor",
    // The choice of the name shown; erased to the one every new account has.
    "latin_name",
    "nder-leaver-mail@example.com",
    "leaver-name",
    "leaver-mail@example.com",
    "Leaver Shown",
    "leaver-password-hash",
    "leaver-subject",
    "leaver-at-the-provider@example.com",
    "leaver-browser",
];

/// Where the identifier of the account [`person`] makes stays once it is erased, with
/// what the first test writes as it: the row itself, what it made and changed, the
/// records about it, and shared course meeting/attendance history (intentionally
/// preserved as a tombstone pointing at the erased account).
const KEEPS_THE_IDENTIFIER: [&str; 19] = [
    "audit_log.actor_id",
    "audit_log.subject_id",
    "blocks.created_by",
    "blocks.fields",
    "blocks.modified_by",
    "body_version_editors.user_id",
    "comment_versions.written_by",
    "containers.created_by",
    "containers.modified_by",
    "course_meetings.host_id",
    "course_meetings.presenter_id",
    "deleted_blocks.block",
    "deleted_blocks.deleted_by",
    "deleted_containers.container",
    "deleted_containers.deleted_by",
    "invitations.created_by",
    "meeting_attendance.user_id",
    "uploads.user_id",
    "users.id",
];

/// Gives a member of the handle's organization the role in it, past the routes.
async fn set_org_role(store: &Store, user_id: &str, role: OrgRole) {
    let set = format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{user_id}' \
         AND org_id IN (SELECT id FROM organizations WHERE owner_id IS NULL)",
        role.as_str()
    );
    run(store, set).await;
}

/// The first user of the instance, who administers it and the test's organization.
pub(crate) async fn founder(test: &TestStore) -> String {
    common::user(test, "founder").await
}

/// An account with everything a person leaves in the tables that are not an
/// organization's: a name, an address, a shown name, a password hash, an identity at a
/// provider, a session, a setting and a credential to set the password anew. A member
/// of the handle's organization and its default workspace.
async fn person(store: &Store) -> String {
    let mut user = User {
        id: new_id(),
        username: "leaver-name".to_owned(),
        // A capital that is no ASCII letter: the databases fold such a letter each in
        // its own way, and the address is found as it is written all the same.
        email: "Ünder-leaver-mail@example.com".to_owned(),
        email_verified_at: Some(T0),
        name: PersonName {
            first_name: "Leaver-First".to_owned(),
            last_name: "Leaver-Last".to_owned(),
            latin_first_name: "Leaver-Latin-First".to_owned(),
            latin_last_name: "Leaver-Latin-Last".to_owned(),
            custom_name: "Leaver Shown".to_owned(),
            name_shown: NameShown::LatinName,
            title: Some(Title::Prof),
            credentials: Vec::from([
                Credential::KrPatentAttorney,
                Credential::KrKoreanMedicineDoctor,
            ]),
        },
        password_hash: "leaver-password-hash".to_owned(),
        ..User::default()
    };
    store.create_user(&mut user).await.expect("stored");
    // The second address, given by another provider, is somebody else's: the provider's
    // word is checked by nobody, and what was mailed there is not the account's.
    for (issuer, email) in [
        (
            "https://provider.example",
            "leaver-at-the-provider@example.com",
        ),
        ("https://other.example", "somebody-else@example.com"),
    ] {
        let identity = Identity {
            issuer,
            subject: "leaver-subject",
        };
        let tied = store.add_identity(&user.id, identity, email).await;
        tied.expect("tied");
    }
    let session = Session {
        id: new_id(),
        user_id: user.id.clone(),
        created_at: T0,
        last_used_at: T0,
        expires_at: T0 + 2 * WAIT,
        user_agent: "leaver-browser".to_owned(),
        ..Session::default()
    };
    let stored = store.create_session(&session, "a session's digest", "leaver-password-hash");
    assert!(stored.await.expect("asked"), "the session is stored");
    let (id, email) = (&user.id, &user.email);
    let stored = store.create_password_reset(id, email, "a credential's digest", T0);
    assert!(stored.await.expect("asked"), "the credential is stored");
    let settings = "INSERT INTO user_settings (user_id, theme, language)";
    run(store, format!("{settings} VALUES ('{id}', 'dark', 'ko')")).await;
    let state = "INSERT INTO user_client_state (user_id, key, value)";
    run(store, format!("{state} VALUES ('{id}', 'seen', 'yes')")).await;
    user.id
}

/// A private board of the workspace whose admin is `user_id`, with a card they wrote.
pub(crate) async fn board_of(store: &Store, workspace_id: &str, user_id: &str) -> (String, String) {
    let mut board = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        title: "a board".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container_with_admin(&mut board, user_id);
    stored.await.expect("the board is stored");
    let mut card = new_block(&board.id, "", BlockType::Card);
    // Quietly, so that its writer does not watch it: the tests that want the card
    // followed say so (`work_on`).
    let quietly = store.telling_nobody();
    let stored = quietly.insert_block(&mut card, user_id).await;
    stored.expect("the card is stored");
    (board.id, card.id)
}

/// A link into the workspace made by `user_id`, under the digest.
pub(crate) async fn link_by(store: &Store, workspace_id: &str, user_id: &str, digest: &str) {
    let link = NewLink {
        workspace_id,
        guest_of: None,
        token_hash: digest,
        created_by: user_id,
        now: T0,
        expires_at: T0 + WAIT,
        max_uses: None,
        mailed: None,
    };
    let made = store.create_invitation(&link).await;
    made.expect("the link is made");
}

/// Writes down that the account made the organization, as the start of one does.
async fn made_by(test: &TestStore, org_id: &str, user_id: &str) {
    let made = format!("UPDATE organizations SET created_by = '{user_id}' WHERE id = '{org_id}'");
    run(test, made).await;
}

/// Erases the account through every step, on the operator's word, and returns what
/// became of it in each organization.
pub(crate) async fn erase(
    test: &TestStore,
    user_id: &str,
    erasing: Erasing,
    now: i64,
) -> Vec<LeftFrom> {
    begin(test, user_id, now, erasing).await;
    let erased = erase_from_organizations(test, user_id, erasing).await;
    let ended = test.finish_account_erasure(user_id, now).await;
    assert_eq!(ended.expect("asked"), ErasureEnd::Erased, "it ends");
    erased
}

async fn begin(test: &TestStore, user_id: &str, now: i64, erasing: Erasing) {
    let begun = test.begin_account_erasure(user_id, now, erasing).await;
    let begun = matches!(begun.expect("asked"), ErasureStart::Begun(_));
    assert!(begun, "the erasing begins");
}

pub(crate) async fn erase_from_organizations(
    test: &TestStore,
    user_id: &str,
    erasing: Erasing,
) -> Vec<LeftFrom> {
    let mut erased = Vec::new();
    let organizations = test.organizations_of_account(user_id).await;
    for org_id in organizations.expect("listed") {
        let store = test.for_org(&org_id).expect("an organization");
        let left = store.erase_account_from_organization(user_id, erasing);
        erased.push(left.await.expect("erased from the organization"));
    }
    erased
}

/// A column of the schema, as the database's own catalog lists it.
struct Column {
    table: String,
    name: String,
    /// Whether it holds bytes, which PostgreSQL shows as hexadecimal unless told.
    bytes: bool,
}

/// Every column of every table of the schema, read from the database's own catalog:
/// a table or a column that is added later is swept with the others.
async fn columns(system: &Store) -> Vec<Column> {
    let listed = read(
        system,
        "SELECT table_name || '.' || column_name || '.' || data_type \
         FROM information_schema.columns WHERE table_schema = current_schema()",
    )
    .await;
    assert!(listed.len() > 200, "found: {}", listed.len());
    let column = |listed: String| {
        let parts: Vec<&str> = listed.splitn(3, '.').collect();
        let [table, name, kind] = parts[..] else {
            panic!("{listed} is a table, a column and a type");
        };
        Column {
            table: table.to_owned(),
            name: name.to_owned(),
            bytes: kind == "bytea" || kind == "blob",
        }
    };
    listed.into_iter().map(column).collect()
}

/// The columns that hold `needle` in some row, of any organization, in any letter
/// case: as text, a value of any type, JSON included; in a column of bytes, the bytes
/// of the needle as it is written and in small letters, whatever bytes are around
/// them.
pub(crate) async fn holding(system: &Store, needle: &str) -> Vec<String> {
    let small = needle.to_lowercase();
    let mut found = Vec::new();
    for column in columns(system).await {
        let (table, name) = (&column.table, &column.name);
        let holds = if column.bytes {
            format!("lower(encode(\"{name}\", 'escape')) LIKE '%{small}%'")
        } else {
            format!("lower(CAST(\"{name}\" AS TEXT)) LIKE '%{small}%'")
        };
        let query = format!("SELECT CAST(count(*) AS TEXT) FROM \"{table}\" WHERE {holds}");
        if count(system, &query).await != 0 {
            found.push(format!("{table}.{name}"));
        }
    }
    found.sort();
    found
}

/// How many rows each table holds, of every organization.
pub(crate) async fn rows_of_every_table(system: &Store) -> BTreeMap<String, i64> {
    let mut rows = BTreeMap::new();
    for column in columns(system).await {
        if rows.contains_key(&column.table) {
            continue;
        }
        let query = format!("SELECT CAST(count(*) AS TEXT) FROM \"{}\"", column.table);
        let counted = count(system, &query).await;
        rows.insert(column.table, counted);
    }
    rows
}

/// What somebody leaves on a card of theirs besides the card: a comment with a version
/// they wrote, a kept version of the body they edited, and that they follow the card.
pub(crate) async fn work_on(store: &Store, board: &str, card: &str, user_id: &str) {
    let mut comment = new_block(board, card, BlockType::Comment);
    let quietly = store.telling_nobody();
    let stored = quietly.insert_block(&mut comment, user_id).await;
    stored.expect("the comment is stored");
    let (comment, t0) = (&comment.id, time_sql(T0));
    for row in [
        format!(
            "comment_versions (block_id, version, files, written_by, written_at) \
             VALUES ('{comment}', 1, '[]', '{user_id}', {t0})"
        ),
        format!(
            "body_versions (block_id, version, body_digest, files, kept_at) \
             VALUES ('{card}', 1, '\\x00'::bytea, '[]', {t0})"
        ),
        format!(
            "body_version_editors (block_id, version, user_id) VALUES ('{card}', 1, '{user_id}')"
        ),
        format!(
            "subscriptions (block_type, block_id, user_id, notified_at, created_at) \
             VALUES ('card', '{card}', '{user_id}', {t0}, {t0})"
        ),
        format!(
            "reactions (block_id, user_id, emoji, created_at) \
             VALUES ('{card}', '{user_id}', '👍', {t0})"
        ),
    ] {
        run(store, format!("INSERT INTO {row}")).await;
    }
}

/// How many rows of each table that names its organization (`org_id`) are the
/// organization's.
pub(crate) async fn rows_of(system: &Store, org_id: &str) -> Vec<(String, i64)> {
    let mut rows = Vec::new();
    for column in columns(system).await {
        if column.name != "org_id" {
            continue;
        }
        let query = format!(
            "SELECT CAST(count(*) AS TEXT) FROM \"{}\" WHERE CAST(org_id AS TEXT) = '{org_id}'",
            column.table
        );
        rows.push((column.table, count(system, &query).await));
    }
    rows.sort();
    assert!(rows.len() > 10, "an organization's tables: {rows:?}");
    rows
}

pub(crate) async fn count(store: &Store, query: &str) -> i64 {
    let counted = read(store, query).await;
    counted[0].parse().expect("a number")
}

/// What a person leaves behind besides what [`person`] stores, in the test's
/// organization: links they made and links mailed to them by `founder`, used and not;
/// a sign-in of theirs held at a provider, and a record that says who their identity
/// is; a board of theirs in the trash; an upload they began on `board`; and what the
/// operator did about their account.
async fn leave_traces(test: &TestStore, founder: &str, leaver: &str, board: &str) {
    // Links of the leaver: one that nobody used, one that somebody did, and two that others
    // were made like, for the recipients of their mail, one whose copy was used and one whose
    // copy was not. And links that somebody else mailed: to the person's address, unused and
    // used, and to an address a provider gave.
    let their_mail = "'Ünder-Leaver-Mail@example.com'";
    let as_written = "'Ünder-leaver-mail@example.com'";
    let other_mail = "'somebody-else@example.com'";
    let like = |hash: &str| format!("(SELECT id FROM invitations WHERE token_hash = '{hash}')");
    let used = like("made like, the copy used");
    let unused = like("made like, the copy unused");
    for (by, digest, recipient, uses, parent) in [
        (leaver, "the leaver's unused link", "NULL", 0, "NULL"),
        (founder, "mailed, unused", their_mail, 0, "NULL"),
        (founder, "mailed, used", as_written, 1, "NULL"),
        (
            founder,
            "mailed to the other address",
            other_mail,
            0,
            "NULL",
        ),
        (leaver, "the leaver's used link", "NULL", 1, "NULL"),
        (leaver, "made like, the copy used", "NULL", 0, "NULL"),
        (
            leaver,
            "a copy that was used",
            "'somebody@example.com'",
            1,
            &*used,
        ),
        (leaver, "made like, the copy unused", "NULL", 0, "NULL"),
        (
            leaver,
            "a copy nobody used",
            "'somebody@example.com'",
            0,
            &*unused,
        ),
    ] {
        link_by(test, &test.workspace_id, by, digest).await;
        let digest = digest.replace('\'', "''");
        let set = format!(
            "UPDATE invitations SET recipient = {recipient}, uses = {uses}, \
             parent_id = {parent} WHERE token_hash = '{digest}'"
        );
        assert_eq!(run(test, set).await, 1, "the link is there");
    }
    // A sign-in through a provider held for somebody of their address to say that the
    // account is theirs (it is tied to no account), a record that says who their identity
    // is, the link back to an address they had before, and an upload they had begun.
    let (org, provider, id, upload) = (&test.org_id, new_id(), new_id(), new_id());
    let (t0, later) = (time_sql(T0), time_sql(T0 + WAIT));
    for row in [
        format!(
            "oidc_providers (id, org_id, issuer, client_id, client_secret, \
             auto_join, enabled, created_at, updated_at) VALUES ('{provider}', '{org}', \
             'https://provider.example', 'client', '', true, true, {t0}, {t0})"
        ),
        format!(
            "oidc_held_sign_ins (held_hash, org_id, provider_id, revision, issuer, \
             subject, email, email_unverified, name, preferred_username, created_at, expires_at) \
             VALUES ('held', '{org}', '{provider}', 1, 'https://provider.example', \
             'somebody at the provider', 'Ünder-LEAVER-MAIL@example.com', false, 'Leaver Shown', \
             'leaver-name', {t0}, {later})"
        ),
        format!(
            "audit_log (id, org_id, actor_id, actor_kind, action, target_id, \
             subject_id, created_at, issuer, identity) VALUES ('{id}', '{org}', '{leaver}', \
             'person', 'oidc_identity_bound', '{org}', '{leaver}', {t0}, \
             'https://provider.example', 'leaver-at-the-provider@example.com')"
        ),
        format!(
            "email_reverts (token_hash, user_id, email, created_at, expires_at) \
             VALUES ('back', '{leaver}', 'Earlier-Leaver-Mail@example.com', {t0}, {t0})"
        ),
        format!(
            "uploads (id, user_id, container_id, name, size, content_type, \
             created_at, expires_at, closed_at, multipart_id) VALUES ('{upload}', '{leaver}', \
             '{board}', 'a file', 1, 'text/plain', {t0}, {later}, NULL, '')"
        ),
    ] {
        run(test, format!("INSERT INTO {row}")).await;
    }
    // A board of theirs in the trash with a card: what stays names them by identifier alone.
    let (thrown_away, _) = board_of(test, &test.workspace_id, leaver).await;
    let deleted = test.delete_container(&thrown_away, leaver).await;
    deleted.expect("to the trash");
    // What the operator did about the account before is on the record.
    let digest = "the operator's digest";
    let stored = test.create_password_reset_by_operator(leaver, digest, T0, None);
    assert!(stored.await.expect("asked"), "the credential is stored");
}

/// What the person wrote stays, under their identifier; so does the record about
/// them, without who their identity is; and of the links, the used ones, without the
/// address they were mailed to.
async fn check_what_stays(test: &TestStore, leaver: &str, board: &str, card: &str) {
    let written = test.get_block(card).await.expect("the card stays");
    assert_eq!(written.created_by, leaver, "the card names its writer");
    let made = test.get_container(board).await.expect("the board stays");
    assert_eq!(made.created_by, leaver, "the board names its maker");
    let records = test.audit_records(AuditPlace::Organization, EVERY).await;
    let mut records = records.expect("read");
    records.retain(|record| record.action == AuditAction::OidcIdentityBound);
    let bound = records.first().expect("the record stays");
    assert_eq!(bound.identity, None, "without who the identity is");
    let issuer = bound.issuer.as_deref();
    assert_eq!(issuer, Some("https://provider.example"), "of the provider");
    let subject = bound.subject.as_ref().map(|subject| subject.id.as_str());
    assert_eq!(subject, Some(leaver), "about the account's identifier");
    // The links: theirs that nobody used and the unused one mailed to them are gone;
    // the used ones stay, the mailed one without the address, and with a copy that
    // was used the link it was made like. The one mailed to an address a provider gave
    // stays with it: it may be somebody else's.
    let mut links = read(test, "SELECT token_hash FROM invitations").await;
    links.sort();
    assert_eq!(
        links,
        [
            "a copy that was used",
            "made like, the copy used",
            "mailed to the other address",
            "mailed, used",
            "the leaver's used link"
        ],
        "the links that were used stay, and the other address's"
    );
    let kept = "SELECT recipient FROM invitations WHERE token_hash = 'mailed to the other address'";
    let kept = read(test, kept).await;
    assert_eq!(kept, ["somebody-else@example.com"], "with its address");
}

/// Records a personal unit progress row for `learner` in a course owned by `owner`.
async fn record_course_progress(store: &Store, workspace_id: &str, owner: &str, learner: &str) {
    let mut course = Container {
        id: new_id(),
        workspace_id: workspace_id.to_owned(),
        visibility: ContainerVisibility::Private,
        kind: ContainerKind::Course,
        title: "erasure course".to_owned(),
        ..Container::default()
    };
    let stored = store.insert_container_with_admin(&mut course, owner).await;
    stored.expect("a course is stored");
    let course = &course.id;
    let lesson = NewUnit {
        title: "lesson".to_owned(),
        ..NewUnit::default()
    };
    let unit = store.create_unit(course, &lesson, CourseLimits::DEFAULT, owner);
    let unit = unit.await.expect("a unit is stored").first.id;
    save_members(store, &[member(course, learner, ContainerRole::Viewer)]).await;
    let progress = UnitProgressChange {
        completion: CompletionChange::Complete,
        last_position: LastPositionChange::Set("leaver-shelf".to_owned()),
    };
    let stored = store.upsert_unit_progress(course, &unit, learner, &progress);
    stored.await.expect("progress is stored");
    record_course_meetings_and_exams(store, course, &unit, learner).await;
    let review = NewUnitReview {
        scheduled_date: "2026-11-25".to_owned(),
        interval_days: 3,
    };
    let stored = store.schedule_unit_review(course, &unit, learner, &review, None);
    stored.await.expect("review is stored");
    let mistake = NewUnitNote {
        kind: UnitNoteKind::Mistake,
        content: "leaver-shelf personal mistake".to_owned(),
    };
    let stored = store.create_unit_note(course, &unit, learner, &mistake);
    stored.await.expect("note is stored");
}

/// Seeds shared course meeting/attendance tombstones and personal exam scores for erasure tests.
async fn record_course_meetings_and_exams(store: &Store, course: &str, unit: &str, learner: &str) {
    let meeting = NewCourseMeeting {
        title: "erasure study".to_owned(),
        starts_at: T0 + 1000,
        location: String::new(),
        unit_ids: vec![unit.to_owned()],
        presenter_id: Some(learner.to_owned()),
        host_id: Some(learner.to_owned()),
        notes: String::new(),
    };
    let meeting = meeting.check_request().expect("valid meeting");
    let meeting = store.create_course_meeting(course, &meeting).await;
    let meeting = meeting.expect("meeting is stored").id;
    let present = AttendanceStatus::Present;
    let stored = store.upsert_meeting_attendance(course, &meeting, learner, present);
    stored.await.expect("attendance is stored");
    let exam = NewCourseExam {
        title: "erasure exam".to_owned(),
        exam_date: Some("2026-12-01".to_owned()),
        max_score: 100.0,
        ..NewCourseExam::default()
    };
    let exam = exam.check_request().expect("valid exam");
    let exam = store.create_course_exam(course, &exam).await;
    let mark = ValidatedMyExamScore {
        score: 88.0,
        note: "leaver-shelf".to_owned(),
    };
    let exam = exam.expect("exam is stored").id;
    let stored = store.upsert_my_exam_score(course, &exam, learner, &mark);
    stored.await.expect("exam score is stored");
}

/// Nothing of the person is in any column of any table once the account is erased;
/// the row keeps its identifier, and what the person wrote and the records about them
/// stay, pointing at it.
#[tokio::test]
async fn an_erased_account_leaves_its_identifier_and_nothing_of_the_person() {
    let test = common::setup().await;
    let system = test.system();
    let founder = founder(&test).await;
    let leaver = person(&test).await;
    let (board, card) = board_of(&test, &test.workspace_id, &leaver).await;
    work_on(&test, &board, &card, &leaver).await;
    // A shelf of their sidebar with the board on it, and a card of somebody else's
    // that names them in a property of people.
    let shelf = Category {
        id: new_id(),
        name: "leaver-shelf".to_owned(),
        user_id: leaver.clone(),
        workspace_id: test.workspace_id.clone(),
        ..Category::default()
    };
    test.create_category(&shelf).await.expect("a shelf");
    let boards = std::slice::from_ref(&board);
    let shelved = test.add_update_category_container(&leaver, &shelf.id, boards);
    shelved.await.expect("the board is on it");
    let (_, assigned) = board_of(&test, &test.workspace_id, &founder).await;
    let assign = format!(
        "UPDATE blocks SET fields = '{{\"properties\":{{\"who\":\"{leaver}\"}}}}' \
         WHERE id = '{assigned}'"
    );
    run(&test, assign).await;
    let workspace_id = &test.workspace_id;
    let people = test.create_team(workspace_id, "some people", &founder);
    let people = people.await.expect("a team of the workspace");
    let added = test.add_team_member(workspace_id, &people, &leaver, &founder);
    added.await.expect("the leaver is in it");
    record_course_progress(&test, workspace_id, &founder, &leaver).await;
    leave_traces(&test, &founder, &leaver, &board).await;
    // The organization is of the leaver's making, as one they started is.
    made_by(&test, &test.org_id, &leaver).await;
    for needle in OF_THE_PERSON {
        let found = holding(&system, needle).await;
        assert!(!found.is_empty(), "{needle} is stored before");
    }
    let named = holding(&system, &leaver).await;
    let maker = "organizations.created_by".to_owned();
    assert!(named.contains(&maker), "who made it, before: {named:?}");

    erase(&test, &leaver, Erasing::AtOnce, T0 + 1).await;

    for needle in OF_THE_PERSON {
        let found = holding(&system, needle).await;
        assert_eq!(found, NOBODY, "{needle} is stored nowhere");
    }
    let left = format!(
        "SELECT username || '|' || email || '|' || display_name || '|' || password_hash \
         || '|' || CAST({} AS TEXT) FROM users WHERE id = '{leaver}'",
        millis_sql("erased_at")
    );
    let nothing = format!("||||{}", T0 + 1);
    let row_is_its_identifier = read(&test, left).await == [nothing];
    assert!(row_is_its_identifier, "the row is its identifier");
    // The identifier stays where it says who wrote or did something, and nowhere else:
    // no membership, nothing that was the person's own.
    assert_eq!(holding(&system, &leaver).await, KEEPS_THE_IDENTIFIER);
    check_what_stays(&test, &leaver, &board, &card).await;
    // The name and the address are free for somebody else.
    let mut again = User {
        id: new_id(),
        username: "leaver-name".to_owned(),
        email: "Ünder-leaver-mail@example.com".to_owned(),
        ..User::default()
    };
    let stored = test.create_user(&mut again).await;
    stored.expect("the name is free");
}

/// An organization names who made it no more once that account is erased, also where
/// the account has no place in it any more: it is found by its maker, and stays with
/// its people.
#[tokio::test]
async fn an_organization_forgets_a_maker_who_left_it_and_is_erased() {
    let test = common::setup().await;
    let system = test.system();
    let founder = founder(&test).await;
    // In no organization: its own space is all it has.
    let maker = common::user(&test.scoped(Tenant::Unset), "maker").await;
    made_by(&test, &test.org_id, &maker).await;
    let places = test.organizations_of_account(&maker).await.expect("listed");
    let made = &test.org_id;
    assert!(places.contains(made), "it has something in what it made");
    let people = async || test.count_rows("organization_members").await.unwrap();
    let people_before = people().await;

    erase(&test, &maker, Erasing::AtOnce, T0 + 1).await;

    let named = holding(&system, &maker).await;
    assert_eq!(named, ["users.id"], "nothing names the account but its row");
    let still = format!(
        "SELECT CAST(id AS TEXT) FROM organizations WHERE id = '{made}' AND created_by IS NULL"
    );
    let still = read(&system, still).await;
    assert_eq!(still, [&**made], "the organization stays");
    assert_eq!(people().await, people_before, "with its people");
    let standing = test.account_deletion_standing(&founder).await;
    assert!(standing.is_ok(), "its administrator is who they were");
}

/// The guard of the audit log lets who an identity is be taken out of the records
/// about an account that is being erased, and nothing else: no other column, no other
/// record, no removal.
#[tokio::test]
async fn the_audit_log_gives_up_who_an_identity_is_and_nothing_else() {
    let test = common::setup().await;
    founder(&test).await;
    let leaver = person(&test).await;
    let stays = common::user(&test, "stays").await;
    let (org, at) = (&test.org_id, time_sql(T0));
    for user_id in [&leaver, &stays] {
        let record = format!(
            "INSERT INTO audit_log (id, org_id, actor_id, actor_kind, action, target_id, \
             subject_id, created_at, issuer, identity) VALUES ('{}', '{org}', '{user_id}', 'person', \
             'oidc_identity_bound', '{org}', '{user_id}', {at}, 'https://provider.example', \
             'who@example.com')",
            new_id()
        );
        run(&test, record).await;
    }
    let of = |user_id: &str| format!("actor_id = '{user_id}' AND identity IS NOT NULL");
    let refused = async |what: &str, statement: String| {
        let answer = test.execute_unchecked(&statement).await;
        let error = answer.expect_err(what).to_string();
        let guard = "a record of the audit log is not changed or removed";
        assert!(error.contains(guard), "{what}: {error}");
    };
    let forget = |whose: String| format!("UPDATE audit_log SET identity = NULL WHERE {whose}");

    // Nobody is being erased: no record gives anything up.
    for user_id in [&leaver, &stays] {
        refused("nobody is being erased", forget(of(user_id))).await;
    }
    begin(&test, &leaver, T0, Erasing::AtOnce).await;
    // Of the record about the account being erased, every other change is refused: of
    // each column to another value, of one that is NULL to a value, and with the
    // identity taken out in the same statement.
    let (workspace, theirs) = (&test.workspace_id, of(&leaver));
    let refusals = [
        "identity = 'somebody.else@example.com'".to_owned(),
        "identity = ''".to_owned(),
        format!("id = '{}'", new_id()),
        format!("actor_id = '{stays}'"),
        format!("subject_id = '{stays}'"),
        "subject_id = NULL".to_owned(),
        "actor_id = NULL, actor_kind = 'server'".to_owned(),
        "action = 'oidc_identity_carried_over'".to_owned(),
        format!("target_id = '{}'", new_id()),
        format!("created_at = {}", time_sql(1)),
        "issuer = 'https://another.example'".to_owned(),
        "action = 'org_ai_updated', issuer = NULL, changes = ARRAY['enabled']".to_owned(),
        "action = 'api_token_revoked', issuer = NULL, token_prefix = 'fvoci_pat_abcdef'".to_owned(),
        format!("workspace_id = '{workspace}', action = 'org_admin_joined', issuer = NULL"),
    ];
    for (idx, change) in refusals.into_iter().enumerate() {
        let column = change.split(' ').next().unwrap_or_default();
        let alone = format!("UPDATE audit_log SET {change} WHERE {theirs}");
        refused(&format!("{idx}: {column}"), alone).await;
        if column != "identity" {
            let with = format!("UPDATE audit_log SET {change}, identity = NULL WHERE {theirs}");
            refused(&format!("{idx}: {column} with the identity"), with).await;
        }
    }
    let removal = format!("DELETE FROM audit_log WHERE {theirs}");
    refused("a removal", removal).await;
    refused("another account's", forget(of(&stays))).await;
    for (act, col, val, change) in [
        (
            "org_ai_updated",
            "changes",
            "ARRAY['enabled']::text[]",
            "changes = ARRAY['model']::text[]",
        ),
        (
            "api_token_revoked",
            "token_prefix",
            "'fvoci_pat_abcdef'",
            "token_prefix = 'fvoci_pat_123456'",
        ),
    ] {
        let id = new_id();
        let record = format!(
            "INSERT INTO audit_log (id, org_id, actor_id, actor_kind, action, target_id, \
             created_at, {col}) VALUES ('{id}', '{org}', '{leaver}', 'person', '{act}', '{org}', \
             {at}, {val})"
        );
        run(&test, record).await;
        for with in ["", ", identity = NULL"] {
            let changed = format!("UPDATE audit_log SET {change}{with} WHERE id = '{id}'");
            refused(col, changed).await;
        }
    }
    assert_eq!(run(&test, forget(of(&leaver))).await, 1, "the leaver's");
    let left = "SELECT CAST(count(*) AS TEXT) FROM audit_log WHERE identity IS NOT NULL";
    assert_eq!(count(&test, left).await, 1, "other keeps identity");
}

/// Where a leaver is in the test's organization, and who is there with them.
struct Places {
    leaver: String,
    /// The administrator of the default workspace who has been one longest on their
    /// own account, and one who has been one for less long.
    heir: String,
    younger: String,
    /// Boards of the default workspace the leaver is the admin of: alone, and with
    /// `younger`.
    passes: String,
    shared: String,
    /// A board of `alone`, a workspace the leaver administers alone.
    orphan: String,
    alone: String,
    /// A workspace in the trash, with a board of the leaver's in the trash too.
    trashed: String,
}

async fn places_of_a_leaver(test: &TestStore, founder: &str) -> Places {
    let [leaver, heir, younger] = users(test, ["leaver", "heir", "younger"]).await;
    // The default workspace: the founder joined it as the organization's
    // administrator, which makes them no heir; two administrators on their own account.
    let (ten, twenty) = (time_sql(10), time_sql(20));
    for (whose, change) in [
        (founder, "via_org_admin = true".to_owned()),
        (&heir, format!("role = 'admin', created_at = {ten}")),
        (&younger, format!("role = 'admin', created_at = {twenty}")),
    ] {
        let set = format!("UPDATE workspace_members SET {change} WHERE user_id = '{whose}'");
        run(test, set).await;
    }
    let (passes, _) = board_of(test, &test.workspace_id, &leaver).await;
    let (shared, _) = board_of(test, &test.workspace_id, &leaver).await;
    save_members(test, &[member(&shared, &younger, ContainerRole::Admin)]).await;
    // A second workspace, of the leaver alone, and a third in the trash.
    let alone = common::workspace(test).await;
    let trashed = common::workspace(test).await;
    for workspace_id in [&alone, &trashed] {
        let let_in = test.add_workspace_member(workspace_id, &leaver, WorkspaceRole::Admin);
        let_in.await.expect("let in");
    }
    let (orphan, _) = board_of(test, &alone, &leaver).await;
    let (in_the_trash, _) = board_of(test, &trashed, &leaver).await;
    let deleted = test.delete_container(&in_the_trash, &leaver).await;
    deleted.expect("to the trash");
    let at = time_sql(T0);
    let trash = format!("UPDATE workspaces SET deleted_at = {at} WHERE id = '{trashed}'");
    run(test, trash).await;
    Places {
        leaver,
        heir,
        younger,
        passes,
        shared,
        orphan,
        alone,
        trashed,
    }
}

/// Asks for the account to be deleted at [`T0`], after [`WAIT`].
async fn ask_to_go(test: &TestStore, user_id: &str) {
    let asked = test.request_account_deletion(user_id, "", T0, T0 + WAIT);
    let asked = matches!(asked.await.expect("asked"), DeletionAsking::Asked(..));
    assert!(asked, "the account is asked to be deleted");
}

/// A board whose only admin is erased passes to the administrator of its workspace who
/// has been one longest on their own account, and that is recorded as the server's; a
/// board of a workspace without one is left for whoever administers it next. The
/// account goes from a workspace in the trash too, and from what its boards in the
/// trash would come back with.
#[tokio::test]
async fn a_board_whose_only_admin_is_erased_passes_to_an_administrator_of_its_workspace() {
    let test = common::setup().await;
    let founder = founder(&test).await;
    let places = places_of_a_leaver(&test, &founder).await;
    let (leaver, heir) = (&places.leaver, &places.heir);
    ask_to_go(&test, leaver).await;
    let erased = erase(&test, leaver, Erasing::AfterTheWait, T0 + WAIT).await;

    let handed = erased.iter().flat_map(|from| &from.handed_over);
    let handed = handed.map(|passed| (&passed.container_id, &passed.heir_id));
    assert_eq!(handed.collect::<Vec<_>>(), [(&places.passes, heir)]);
    let mut left: Vec<&String> = erased.iter().flat_map(|from| &from.left).collect();
    left.sort_unstable();
    let mut workspaces = [&test.workspace_id, &places.alone, &places.trashed];
    workspaces.sort_unstable();
    assert_eq!(left, workspaces, "every one, that in the trash too");
    let admins = async |container_id: &str| {
        let admins = format!(
            "SELECT CAST(user_id AS TEXT) FROM container_members \
             WHERE container_id = '{container_id}' AND role = 'admin' ORDER BY 1"
        );
        read(&test, admins).await
    };
    assert_eq!(admins(&places.passes).await, [&**heir]);
    let kept = admins(&places.shared).await;
    assert_eq!(kept, [&*places.younger], "an admin it had stays its admin");
    assert_eq!(admins(&places.orphan).await, NOBODY, "nobody to pass to");
    let recorded = test.audit_records(AuditPlace::Workspace(&test.workspace_id), EVERY);
    let mut passing = recorded.await.expect("read");
    passing.retain(|record| record.target_id == places.passes);
    let passing = passing.first().expect("the passing is recorded");
    assert_eq!(passing.action, AuditAction::AddedToContainer);
    assert_eq!(passing.actor, AuditRecordActor::Server);
    let subject = passing.subject.as_ref().map(|subject| &subject.id);
    assert_eq!(subject, Some(heir));
    let in_the_trash = format!(
        "SELECT CAST(count(*) AS TEXT) FROM deleted_containers \
         WHERE CAST(members AS TEXT) LIKE '%{leaver}%' OR CAST(places AS TEXT) LIKE '%{leaver}%'"
    );
    let in_the_trash = count(&test, &in_the_trash).await;
    assert_eq!(in_the_trash, 0, "it comes back without the account");
}

/// The question of the asking is asked again when the erasing begins: an account that
/// has become the only administrator of an organization with other people is not
/// erased, and nothing of it changes; once somebody else administers it, it is.
#[tokio::test]
async fn an_account_that_became_the_only_administrator_meanwhile_is_not_erased() {
    let test = common::setup().await;
    let founder = founder(&test).await;
    let second = common::user(&test, "second").await;
    let second_administers = async |administers: bool| {
        let role = if administers {
            OrgRole::Admin
        } else {
            OrgRole::Member
        };
        set_org_role(&test, &second, role).await;
        let set = format!("UPDATE users SET is_admin = {administers} WHERE id = '{second}'");
        run(&test, set).await;
    };
    let begin_at = async |now: i64, erasing: Erasing| {
        let begun = test.begin_account_erasure(&founder, now, erasing).await;
        begun.expect("asked")
    };
    second_administers(true).await;
    ask_to_go(&test, &founder).await;

    // Not before its wait ran out.
    let ran_out = T0 + WAIT;
    let early = begin_at(ran_out - 1, Erasing::AfterTheWait).await;
    assert_eq!(early, ErasureStart::Waits);
    let due = async |now: i64| test.accounts_to_erase(now).await.expect("listed");
    assert_eq!(due(ran_out - 1).await, NOBODY);
    assert_eq!(due(ran_out).await, [&*founder]);

    // The other administrator is one no more by then.
    second_administers(false).await;
    let refused = begin_at(ran_out, Erasing::AfterTheWait).await;
    let ErasureStart::Refused(standing) = refused else {
        panic!("the only administrator was erased");
    };
    assert!(standing.last_instance_admin);
    assert_eq!(standing.sole_admin_of.len(), 1);
    let waits_still = test.account_by_id(&founder).await.expect("read");
    assert_eq!(waits_still.username, "founder");
    // The operator's word does not go past it either.
    let refused = begin_at(ran_out, Erasing::AtOnce).await;
    assert!(matches!(refused, ErasureStart::Refused(_)));

    // With an administrator again, the next run erases it; and then it is not taken back.
    second_administers(true).await;
    begin(&test, &founder, ran_out + 1, Erasing::AfterTheWait).await;
    let taken_back = test.cancel_account_deletion(&founder, ran_out + 2).await;
    assert!(!taken_back.expect("asked"), "an erasing that began");
}

/// An erasing that was cut off after its first step, or between two organizations, is
/// found again by its mark and ends when it is run again; it does not end while the
/// account still has a place somewhere.
#[tokio::test]
async fn an_erasing_that_was_cut_off_is_taken_up_and_ends() {
    let test = common::setup().await;
    founder(&test).await;
    let leaver = person(&test).await;
    board_of(&test, &test.workspace_id, &leaver).await;
    let held = async || {
        let held = test.is_address_held("Ünder-LEAVER-mail@example.com").await;
        held.expect("asked")
    };
    let finish = async |now: i64| {
        let ended = test.finish_account_erasure(&leaver, now).await;
        ended.expect("asked")
    };
    let due = async |now: i64| test.accounts_to_erase(now).await.expect("listed");

    begin(&test, &leaver, T0, Erasing::AtOnce).await;
    assert!(held().await, "the account's until the erasing ends");
    // Cut off here: the account has its places still, and is not ended. The mark finds it
    // again, whatever its wait.
    assert_eq!(finish(T0 + 1).await, ErasureEnd::StillPlaced);
    assert_eq!(due(T0 + 1).await, [&*leaver]);
    // Taken up: the first step says it began, and the rest is done once.
    begin(&test, &leaver, T0 + 2, Erasing::AfterTheWait).await;
    erase_from_organizations(&test, &leaver, Erasing::AfterTheWait).await;
    let again = erase_from_organizations(&test, &leaver, Erasing::AfterTheWait).await;
    assert_eq!(again, [], "no organization is left to go from");
    assert_eq!(finish(T0 + 3).await, ErasureEnd::Erased);
    assert_eq!(finish(T0 + 4).await, ErasureEnd::ErasedBefore, "once");
    assert!(!held().await, "and the address is nobody's");
    assert_eq!(due(T0 + 5).await, NOBODY);
    let gone = test.begin_account_erasure(&leaver, T0 + 5, Erasing::AtOnce);
    assert_eq!(gone.await.expect("asked"), ErasureStart::NotThere);
}

/// What is left of an erased account is answered to whoever asks by its identifier,
/// whether they saw the account before or not: a mention of it in what they read is a
/// deleted user's. By name it is found by nobody; an account in use that the seer
/// does not see is still not answered.
#[tokio::test]
async fn an_erased_account_is_answered_by_its_identifier_to_whoever_asks() {
    let test = common::setup().await;
    let seer = founder(&test).await;
    let leaver = person(&test).await;
    // Somebody the seer shares no workspace with, and wrote nothing the seer reads.
    let elsewhere = common::workspace(&test).await;
    let unseen = common::user(&test, "unseen").await;
    let out = format!("DELETE FROM workspace_members WHERE user_id = '{unseen}'");
    run(&test, out).await;
    common::works_in(&test, &elsewhere, &unseen).await;
    erase(&test, &leaver, Erasing::AtOnce, T0).await;

    let sight = |looking| Sight::InWorkspace {
        seer_id: &seer,
        workspace_id: &test.workspace_id,
        reach: Reach::Workspace,
        looking,
    };
    let asked = [leaver.clone(), unseen.clone()];
    let found = test.get_users_in_sight(sight(Looking::ByName), &asked);
    let found = found.await.expect("asked");
    assert_eq!(found.len(), 1, "the one that was erased alone");
    assert_eq!(found[0].id, leaver, "by its identifier");
    let shown = (&found[0].username, &found[0].email, &found[0].display_name);
    let nothing = String::new();
    assert_eq!(shown, (&nothing, &nothing, &nothing), "and nothing else");
    let among = test.search_users_in_sight(sight(Looking::AmongPeople), "");
    for user in among.await.expect("searched") {
        assert_ne!(user.id, leaver, "among the people it is not");
    }
    // Across the wall too, and there alone: somebody of another organization is
    // answered what is left of the erased account, and nobody of this one.
    let (other_org, other_workspace) = common::organization(&test.system(), "Other").await;
    let other_store = test.for_org(&other_org).expect("an organization");
    let outsider = common::user(&other_store, "outsider").await;
    let from_outside = Sight::InWorkspace {
        seer_id: &outsider,
        workspace_id: &other_workspace,
        reach: Reach::Workspace,
        looking: Looking::ByName,
    };
    let asked = [leaver.clone(), unseen, seer.clone()];
    let found = other_store.get_users_in_sight(from_outside, &asked);
    let found = found.await.expect("asked");
    assert_eq!(found.len(), 1, "of the erased account, nobody in use");
    assert_eq!((&found[0].id, &found[0].username), (&leaver, &nothing));
}

/// The guard of the audit log names every column but `identity`, the one that may be
/// set to nothing: a column added to the table later is to be named in it too, or it
/// could be changed with `identity`.
#[tokio::test]
async fn the_audit_logs_guard_names_every_column_of_the_table() {
    const COLS: &str = "action actor_id actor_kind changes created_at id identity issuer org_id \
                        subject_id target_id token_prefix workspace_id";
    let test = common::setup().await;
    let mut columns = columns(&test.system()).await;
    columns.retain(|column| column.table == "audit_log");
    let mut names: Vec<String> = columns.into_iter().map(|column| column.name).collect();
    names.sort();
    assert_eq!(names.join(" "), COLS, "a new one is added to its guard too");
    let baseline = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schema/postgres/0001_baseline.sql"
    );
    let guard = std::fs::read_to_string(baseline).expect("the baseline");
    for name in names.iter().filter(|name| *name != "identity") {
        // As a whole word: `OLD.id` is not found in `OLD.identity`.
        let old_value = format!("OLD.{name}");
        let compared = guard.match_indices(&old_value).any(|(at, _)| {
            !guard[at + old_value.len()..]
                .starts_with(|next: char| next.is_ascii_alphanumeric() || next == '_')
        });
        assert!(compared, "the guard compares {name}");
    }
}

//! Integration tests for user storage, lookup, password updates, and user search.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use fvoci_model::{
    CLIENT_STATE_MAX_ENTRIES, ClientStatePatch, Density, InstanceRole, Session, Theme, User,
    UserSettings, UserSettingsPatch, new_id,
};
use fvoci_store::testing::time_sql;
use fvoci_store::{AdminChange, Founding, Looking, Reach, Sight, Store, StoreError, Taken};
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::calls::not_found;
use crate::common;
use crate::rows::users;

fn now_millis() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let millis = since.expect("the clock is past the epoch").as_millis();
    i64::try_from(millis).expect("the current time fits in 64 bits")
}

/// A user who is not stored yet.
fn user_of(username: &str, email: &str) -> User {
    User {
        id: new_id(),
        username: username.to_owned(),
        email: email.to_owned(),
        ..User::default()
    }
}

/// A user who is not stored yet, with an address made of the name.
fn new_user(username: &str) -> User {
    user_of(username, &format!("{username}@example.com"))
}

async fn create_user(store: &Store, mut user: User) -> User {
    let created = store.create_user(&mut user).await;
    created.expect("the user is created");
    user
}

/// The refusal of a user who is not to be stored.
async fn refused(store: &Store, mut user: User) -> StoreError {
    let created = store.create_user(&mut user).await;
    created.expect_err("the user is refused")
}

/// Users are looked up by a list of identifiers that must all be found: text that is no
/// identifier matches nobody.
#[tokio::test]
async fn get_users_list() {
    let test = common::setup().await;
    let [one, two] = users(&test, ["user1-username", "user2-username"]).await;
    let list = async |ids: [&str; 2]| test.get_users_list(&ids.map(str::to_owned)).await;

    let mut found: Vec<String> = Vec::new();
    for user in list([&one, &two]).await.expect("both are found") {
        found.push(user.id);
    }
    found.sort_unstable();
    let mut both = [one.clone(), two.clone()];
    both.sort_unstable();
    assert_eq!(found, both);
    for ids in [
        [&*two, &new_id()],
        [&new_id(), &new_id()],
        [&one, "non-existent"],
    ] {
        not_found(list(ids).await);
    }
}

/// A bag of client state with these entries, and without those.
fn patch_of(updated: &[(&str, &str)], deleted: &[&str]) -> ClientStatePatch {
    ClientStatePatch {
        updated_fields: bag(updated),
        deleted_fields: deleted.iter().map(|&name| name.to_owned()).collect(),
    }
}

fn bag(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    let entries = entries.iter();
    entries
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// What a created user gets stamped with, how a read finds them and what it fills in, and
/// what is one user's alone.
#[tokio::test]
async fn create_user_stamps_times_and_reads_back_the_stored_members() {
    let test = common::setup().await;
    assert_eq!(test.get_users_by_workspace().await.unwrap(), []);
    let before = now_millis();
    let user = User {
        password_hash: "hash".to_owned(),
        created_at: 1,
        updated_at: 2,
        deleted_at: Some(3),
        ..new_user("leia")
    };
    let id = user.id.clone();
    let user = create_user(&test, user).await;
    assert_eq!((&user.id, &*user.username), (&id, "leia"), "as given");
    assert!(user.created_at >= before, "created_at is the current time");
    assert_eq!(user.updated_at, user.created_at);
    assert_eq!(user.deleted_at, None, "a new user is never deleted");
    let got = test.get_user_by_id(&user.id).await.unwrap();
    assert_eq!(got, user, "everything stored reads back");

    // The identifier, the name and the address are each one user's.
    let same_id = User {
        id: user.id.clone(),
        ..new_user("luke")
    };
    let error = refused(&test, same_id).await;
    assert!(matches!(error, StoreError::Database(_)), "got {error:?}");
    let namesake = user_of("leia", "namesake@example.com");
    for (second, taken, said) in [
        (namesake, Taken::Username, "the user name is taken"),
        (
            user_of("organa", &user.email),
            Taken::Email,
            "the email address is taken",
        ),
    ] {
        let error = refused(&test, second).await;
        assert!(
            matches!(error, StoreError::Conflict(of) if of == taken),
            "{taken:?}: got {error:?}"
        );
        assert_eq!(error.to_string(), said);
    }
    // Text that is not an identifier is no user's identifier.
    let unnamed = User {
        id: "not-an-id".to_owned(),
        ..new_user("han")
    };
    let error = refused(&test, unnamed).await;
    assert!(
        matches!(&error, StoreError::InvalidId(refused) if refused == "not-an-id"),
        "got {error:?}"
    );
    let listed = test.get_users_by_workspace().await.unwrap();
    assert_eq!(listed.len(), 1, "none of the refused users was stored");
    assert_eq!(listed[0].username, "leia");
    let got = test.get_user_by_id(&user.id).await.unwrap();
    assert_eq!(got, user, "the refused users changed nothing");

    for nobody in [new_id(), "nonexistent".to_owned()] {
        let error = test.get_user_by_id(&nobody).await.unwrap_err();
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
        let error = test.get_user_by_username(&nobody).await.unwrap_err();
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
        let error = test.get_user_by_email(&nobody).await.unwrap_err();
        assert!(matches!(error, StoreError::NotFound(_)), "got {error:?}");
    }
}

/// A name and an address are one user's whatever their letter case: a second user with
/// either, spelled in another case, is refused as a conflict that says which is taken.
#[tokio::test]
async fn a_name_or_an_address_in_another_letter_case_is_taken() {
    let test = common::setup().await;
    let count = async || test.get_registered_user_count().await.expect("counted");
    assert_eq!(count().await, 0);
    let han = create_user(&test, user_of("Han.Solo", "Han@Example.com")).await;

    for (username, email, taken, said) in ["han.solo", "HAN.SOLO", "hAN.sOLO"]
        .map(|name| {
            let said = "the user name is taken";
            (name, "smuggler@example.com", Taken::Username, said)
        })
        .into_iter()
        .chain(
            ["han@example.com", "HAN@EXAMPLE.COM", "hAN@eXAMPLE.COM"].map(|email| {
                let said = "the email address is taken";
                ("smuggler", email, Taken::Email, said)
            }),
        )
    {
        let error = refused(&test, user_of(username, email)).await;
        assert!(
            matches!(error, StoreError::Conflict(of) if of == taken),
            "{username} <{email}>: {taken:?} is taken: got {error:?}"
        );
        assert_eq!(error.to_string(), said, "{username} <{email}>");
        assert!(!error.is_not_found(), "a conflict is not a missing record");
    }
    // Both taken at once: a conflict, of whichever the database looks at first.
    let error = refused(&test, user_of("han.solo", "han@example.com")).await;
    assert!(matches!(error, StoreError::Conflict(_)), "got {error:?}");
    assert_eq!(count().await, 1, "none of the refused users was stored");
    let stored = test.get_user_by_id(&han.id).await.unwrap();
    assert_eq!(
        (stored.username.as_str(), stored.email.as_str()),
        ("Han.Solo", "Han@Example.com"),
        "the first user keeps the name and the address as given"
    );

    // A name that only resembles the taken one is free: the comparison is of whole
    // names, and `_` is no wildcard.
    create_user(&test, user_of("han_solo", "han_solo@example.com")).await;
    create_user(&test, user_of("han.sol", "han@example.co")).await;
    for (name, users) in [("leia", 4), ("luke", 5)] {
        create_user(&test, new_user(name)).await;
        assert_eq!(count().await, users, "each user made is counted");
    }
}

/// Lookups by name and by email address ignore the case of ASCII letters, and find the
/// user as stored. So does setting a password by name.
#[tokio::test]
async fn user_lookups_ignore_ascii_case() {
    let test = common::setup().await;
    let han = create_user(&test, user_of("Han.Solo", "Han@Example.com")).await;
    let leia = User {
        password_hash: "leia-hash".to_owned(),
        ..new_user("leia")
    };
    let leia = create_user(&test, leia).await;

    for name in ["Han.Solo", "han.solo", "HAN.SOLO", "hAN.sOLO"] {
        let found = test.get_user_by_username(name).await.expect(name);
        assert_eq!((&*found.id, &*found.username), (&*han.id, "Han.Solo"));
        assert_eq!(found.email, "Han@Example.com", "{name}");
    }
    for email in [
        "Han@Example.com",
        "han@example.com",
        "HAN@EXAMPLE.COM",
        "hAN@eXAMPLE.COM",
    ] {
        let found = test.get_user_by_email(email).await.expect(email);
        assert_eq!((&*found.id, &*found.email), (&*han.id, "Han@Example.com"));
        assert_eq!(found.username, "Han.Solo", "{email}");
    }
    let found = test.get_user_by_username("LEIA").await.unwrap();
    assert_eq!(found.id, leia.id, "each name finds its own user");

    // Only the case is ignored: the whole name is compared, a name is not an address,
    // and `%` and `_` are not wildcards. (A name that differs in the case of a letter
    // beyond ASCII follows the locale of the database, and is not pinned here.)
    for name in ["han", "han.solo ", "han_solo", "%", "Han@Example.com", ""] {
        let error = test.get_user_by_username(name).await.expect_err(name);
        assert!(error.is_not_found(), "{name:?}: got {error:?}");
        assert_eq!(error.to_string(), "{user} not found", "{name:?}");
    }
    for email in ["han@example", "han_example.com", "%", "Han.Solo", ""] {
        not_found(test.get_user_by_email(email).await);
    }

    // The password is set for that user alone, and changed by them from the one just set.
    let has_hash = async |user: &User, hash: &str| {
        let found = test.get_user_by_id(&user.id).await.expect("the user");
        found.password_hash == hash
    };
    let set = test.reset_user_password("hAN.sOLO", "new-hash").await;
    assert_eq!(set.unwrap().user_id, han.id, "whose password was set");
    assert!(has_hash(&han, "new-hash").await);
    assert!(has_hash(&leia, "leia-hash").await, "another's stays");
    let session = new_id();
    let changed = test.change_user_password(&han.id, "new-hash", "newer", &session, "unused");
    assert!(changed.await.unwrap().is_some(), "from the hash seen");
    assert!(has_hash(&han, "newer").await);
}

/// The search is a substring match on the user name of at most ten users, ignoring the
/// case of every letter, in which `%` and `_` are characters.
#[tokio::test]
async fn a_search_of_users_matches_substrings_of_the_user_name() {
    let test = common::setup().await;
    // The search is of the users of a workspace, as one of them sees them.
    let seer = common::user(&test, "seer").await;
    let workspace_id = common::workspace_of(&test, &[&seer]).await;
    let sight = Sight::InWorkspace {
        seer_id: &seer,
        workspace_id: &workspace_id,
        reach: Reach::Workspace,
        looking: Looking::AmongPeople,
    };
    let search = async |query: &str| {
        let found = test.search_users_in_sight(sight, query).await;
        let found = found.expect("a query is data, whatever it contains");
        let names = found.into_iter().map(|user| user.username);
        names.collect::<Vec<_>>()
    };
    assert_eq!(search("anything").await, [""; 0], "nobody else, no error");

    let troopers = (0..12).map(|index| format!("Trooper.{index}"));
    let names = troopers.chain(["yoda".to_owned(), "Ödön".to_owned()]);
    for (index, name) in names.enumerate() {
        let user = user_of(&name, &format!("search.{index}@example.com"));
        let user = create_user(&test, user).await;
        common::works_in(&test, &workspace_id, &user.id).await;
    }
    let found = search("oop").await;
    assert_eq!(found.len(), 10, "at most ten of the twelve matches");
    assert!(
        found.iter().all(|name| name.starts_with("Trooper.")),
        "got {found:?}"
    );
    assert_eq!(search("").await.len(), 10, "every user, the seer too");
    for (query, wanted) in [
        ("Trooper.11", &["Trooper.11"][..]),
        ("trooper.11", &["Trooper.11"]),
        ("öDÖN", &["Ödön"]),
        // Neither a wildcard, an address nor SQL.
        ("y_d", &[]),
        ("o%", &[]),
        ("example.com", &[]),
        ("' OR '1'='1", &[]),
    ] {
        assert_eq!(search(query).await, wanted, "{query}");
    }
}

/// Updates of users that do not exist change nothing. A password set by name fails with
/// an error that is not a "not found"; a password changed by identifier answers that
/// nothing was changed, as it does when the password is another one by now.
#[tokio::test]
async fn updates_of_missing_users_fail() {
    let test = common::setup().await;
    let by_name = test.reset_user_password("ghost", "hash").await;
    let by_name = by_name.expect_err("there is no such user");
    assert_eq!(by_name.to_string(), "user not found (ghost)");
    assert!(!by_name.is_not_found(), "reported as a server error");

    let [ghost, session] = [new_id(), new_id()];
    let by_id = test.change_user_password(&ghost, "", "hash", &session, "unused-digest");
    let by_id = by_id.await.expect("a change for no user is answered");
    assert!(by_id.is_none(), "nobody has a hash to replace");
    not_found(test.get_user_by_id(&ghost).await);

    // Text that is not an identifier is refused as such before any user is looked for.
    let no_id = test.change_user_password("ghost", "", "hash", &session, "unused-digest");
    let no_id = no_id.await.expect_err("no identifier");
    assert!(
        matches!(&no_id, StoreError::InvalidId(refused) if refused == "ghost"),
        "got {no_id:?}"
    );
}

/// The bag of client state is kept per user, and a patch returns the bag as it is
/// afterwards, by name.
#[tokio::test]
async fn user_preferences_are_per_user_and_ordered() {
    let test = common::setup().await;
    let [one, other] = users(&test, ["user-a", "user-b"]).await;
    let state = async |user: &str| test.get_client_state(user).await.expect("read");
    let patch = async |user: &str, updated: &[(&str, &str)], deleted: &[&str]| {
        let patch = patch_of(updated, deleted);
        let patched = test.patch_client_state(user, &patch).await;
        let patched = patched.expect("the bag is patched");
        assert_eq!(state(user).await, patched, "what is returned is stored");
        patched
    };
    assert_eq!(state(&one).await, bag(&[]));

    let three = [("b", "1"), ("a", "2"), ("c", "3")];
    assert_eq!(patch(&one, &three, &[]).await, bag(&three));
    patch(&other, &[("a", "other")], &[]).await;
    let without_c = patch(&one, &[], &["c"]).await;
    assert_eq!(without_c, bag(&[("a", "2"), ("b", "1")]));
    let mixed = patch(&one, &[("a", "4"), ("d", "5")], &["b", "missing"]).await;
    assert_eq!(mixed, bag(&[("a", "4"), ("d", "5")]));
    assert_eq!(state(&other).await, bag(&[("a", "other")]));
    // A name that is both updated and deleted ends up deleted.
    assert_eq!(patch(&other, &[("a", "again")], &["a"]).await, bag(&[]));

    // Text that is not an identifier names no user: it has no client state, and none
    // is stored for it.
    assert_eq!(state("not-a-user").await, bag(&[]));
    let patch = patch_of(&[("a", "1")], &[]);
    let refused = test.patch_client_state("not-a-user", &patch).await;
    let error = refused.expect_err("no user");
    assert!(
        matches!(&error, StoreError::UserNotFound(user) if user == "not-a-user"),
        "got {error:?}"
    );
    assert_eq!(state("not-a-user").await, bag(&[]));
}

/// A time in milliseconds for the sessions of the tests below, and one at which they
/// are valid.
const SESSION_MADE: i64 = 1_800_000_000_000;
const SESSION_VALID: i64 = SESSION_MADE + 1;

/// Stores a session of the user under the digest, opened with the password hash that
/// was `seen`, which must be the user's. Returns the identifier of the session.
pub(crate) async fn open_session_under(
    store: &Store,
    user_id: &str,
    digest: &str,
    seen: &str,
) -> String {
    let session = Session {
        id: new_id(),
        user_id: user_id.to_owned(),
        created_at: SESSION_MADE,
        last_used_at: SESSION_MADE,
        expires_at: SESSION_MADE + 1000,
        user_agent: "a browser".to_owned(),
        ..Session::default()
    };
    let stored = store.create_session(&session, digest, seen).await;
    let stored = stored.expect("the session is stored");
    assert!(stored, "the user has the password hash that was seen");
    session.id
}

/// Whether a session is found under the digest; `user_row_deletion::open_session` stores
/// a user's under the user's identifier.
pub(crate) async fn has_session(store: &Store, digest: &str) -> bool {
    let found = store.get_session(digest, SESSION_VALID, SESSION_MADE - 1);
    match found.await {
        Ok(_) => true,
        Err(StoreError::NoRows) => false,
        Err(other) => panic!("looking a session up failed: {other:?}"),
    }
}

// -- administrators of the instance -------------------------------------------------

/// The first user stored is the administrator, whatever the caller says about it, and
/// no user after that is. The instance counts as bootstrapped from then on.
#[tokio::test]
async fn the_first_user_is_the_administrator() {
    let test = common::setup().await;
    assert!(!test.is_bootstrapped().await.unwrap(), "no user yet");
    let first = create_user(&test, new_user("first")).await;
    let claiming = User {
        is_admin: true,
        ..new_user("second")
    };
    let second = create_user(&test, claiming).await;
    for (user, expected) in [(&first, true), (&second, false)] {
        assert_eq!(user.is_admin, expected, "{}", user.username);
        let stored = test.get_user_by_id(&user.id).await.unwrap();
        assert_eq!(stored.is_admin, expected, "{}: stored", user.username);
    }
    assert!(test.is_bootstrapped().await.unwrap(), "there was a first");
}

/// A user whose registration fails is not the first user: the next one is.
#[tokio::test]
async fn a_user_who_was_not_stored_was_not_the_first() {
    let test = common::setup().await;
    let invalid = User {
        id: "no identifier".to_owned(),
        ..new_user("invalid")
    };
    let error = refused(&test, invalid).await;
    assert!(matches!(error, StoreError::InvalidId(_)), "{error:?}");
    assert!(!test.is_bootstrapped().await.unwrap(), "nothing is decided");

    let mut first = new_user("first");
    let started = test.sign_up(&mut first, "the first organization", Founding::First);
    let workspace_id = started.await.expect("the first user starts it");
    assert!(first.is_admin, "and is the administrator");
    assert_eq!(workspace_id, test.workspace_id, "of the workspace there is");

    let mut late = new_user("late");
    let refused = test.sign_up(&mut late, "a late organization", Founding::First);
    let error = refused.await.expect_err("nobody else gets in as the first");
    assert!(matches!(error, StoreError::NotFirstUser), "{error:?}");
    not_found(test.get_user_by_id(&late.id).await);
}

/// How many of the users stored are administrators.
async fn administrators(store: &Store) -> usize {
    let users = store.get_users_by_workspace().await;
    let users = users.expect("the users are read");
    users.iter().filter(|user| user.is_admin).count()
}

/// Who is first is decided with the insertion. Of users stored at once into an empty
/// instance, exactly one is the administrator; of those who come as "the first", exactly
/// one gets in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_users_stored_at_once_one_is_the_first() {
    const ROUNDS: usize = 12;
    const RACERS: usize = 6;
    for round in 0..ROUNDS {
        let test = common::setup().await;
        let as_first = round % 2 == 0;
        let mut racers = JoinSet::new();
        for index in 0..RACERS {
            let store = test.store.clone();
            racers.spawn(async move {
                let mut user = new_user(&format!("racer{index}"));
                let outcome = if as_first {
                    let started = store.sign_up(&mut user, "the organization", Founding::First);
                    started.await.map(drop)
                } else {
                    store.create_user(&mut user).await
                };
                (user.is_admin, outcome)
            });
        }
        let (mut stored, mut admins) = (0, 0);
        for (is_admin, outcome) in racers.join_all().await {
            match outcome {
                Ok(()) => {
                    stored += 1;
                    admins += usize::from(is_admin);
                }
                Err(StoreError::NotFirstUser) if as_first => {}
                Err(error) => panic!("round {round}: {error:?}"),
            }
        }
        let expected = if as_first { 1 } else { RACERS };
        assert_eq!((stored, admins), (expected, 1), "round {round}");
        assert_eq!(administrators(&test).await, 1, "round {round}: stored");
    }
}

/// `set_user_admin` makes and unmakes administrators, says what it did, and refuses to
/// take the role from the only one. A deactivated administrator does not count.
#[tokio::test]
async fn set_user_admin_keeps_one_administrator() {
    use InstanceRole::{Administrator, User as Ordinary};
    let test = common::setup().await;
    let [admin, other] = users(&test, ["admin", "other"]).await;
    let set = async |user: &str, role, by: &str| {
        let answer = test.set_user_admin(user, role, by).await;
        answer.expect("no failure")
    };
    let is_admin = async |user: &str| {
        let user = test.get_user_by_id(user).await;
        user.expect("the user is stored").is_admin
    };

    let refused = set(&admin, Ordinary, &admin).await;
    assert_eq!(refused, AdminChange::LastAdmin, "the only one stays one");
    assert!(is_admin(&admin).await, "nothing changed");
    for nobody in [new_id(), "no identifier".to_owned()] {
        let refused = set(&nobody, Administrator, &nobody).await;
        assert_eq!(refused, AdminChange::NoSuchUser, "{nobody}");
    }
    let refused = set(&other, Administrator, &other).await;
    assert_eq!(refused, AdminChange::NotAnAdministrator, "nobody by one");
    assert!(!is_admin(&other).await, "nothing changed");

    let AdminChange::Done(made) = set(&other, Administrator, &admin).await else {
        panic!("the other user is made an administrator");
    };
    assert_eq!((&made.id, made.is_admin), (&other, true), "as stored");
    let AdminChange::Done(unmade) = set(&admin, Ordinary, &admin).await else {
        panic!("with another administrator, the first may step down");
    };
    assert!(!unmade.is_admin, "the first is none any more");

    // The other one is the only administrator now. A deactivated administrator next to
    // them would not change that.
    set(&admin, Administrator, &other).await;
    let at = time_sql(1);
    let deactivate = format!("UPDATE users SET deleted_at = {at} WHERE id = '{admin}'");
    common::execute_raw(&test.database_connection(), &deactivate).await;
    let refused = set(&other, Ordinary, &other).await;
    assert_eq!(refused, AdminChange::LastAdmin, "none to count on");
    let refused = set(&admin, Ordinary, &admin).await;
    assert_eq!(refused, AdminChange::NoSuchUser, "not there to change");
}

/// The check for another administrator and the write are one step: of two
/// administrators who step down at once, one is refused and stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_administrators_who_step_down_at_once_one_stays() {
    const ROUNDS: usize = 40;
    let test = common::setup().await;
    let both = users(&test, ["first", "second"]).await;
    for round in 0..ROUNDS {
        for user in &both {
            let made = test.make_admin_by_operator(user, None).await;
            made.expect("both are administrators before the round");
        }
        let mut racers = JoinSet::new();
        for user in both.clone() {
            let store = test.store.clone();
            racers.spawn(async move {
                let stepping_down = store.set_user_admin(&user, InstanceRole::User, &user);
                stepping_down.await.expect("no failure")
            });
        }
        let outcomes = racers.join_all().await;
        let refused = outcomes
            .iter()
            .filter(|one| **one == AdminChange::LastAdmin);
        assert_eq!(refused.count(), 1, "round {round}: {outcomes:?}");
        assert_eq!(administrators(&test).await, 1, "round {round}: one is left");
    }
}

// -- settings and the bag of client state ----------------------------------------------

/// The change to the settings that the members of a request make.
fn settings_patch(members: Value) -> UserSettingsPatch {
    let Value::Object(members) = members else {
        panic!("a change to the settings is an object, not {members}");
    };
    UserSettingsPatch::from_members(&members).expect("a valid change to the settings")
}

/// Settings are stored per user, apart from the bag of client state: a setting and an
/// entry of the bag may have the same name. Setting replaces, resetting puts the default
/// back, and every setting as it is afterwards is returned.
#[tokio::test]
async fn settings_are_stored_per_user_and_apart_from_client_state() {
    let test = common::setup().await;
    let [one, other] = users(&test, ["user-a", "user-b"]).await;
    let settings = async |user: &str| test.get_user_settings(user).await.expect("read");
    let set = async |members: Value| {
        let change = settings_patch(members);
        let after = test.patch_user_settings(&one, &change).await;
        let after = after.expect("the settings are changed");
        assert_eq!(settings(&one).await, after, "what is returned is stored");
        after
    };
    assert_eq!(settings(&one).await, UserSettings::default());

    let dark = UserSettings {
        theme: Theme::Dark,
        density: Density::Compact,
        ..UserSettings::default()
    };
    let after = set(json!({ "theme": "dark", "density": "compact" })).await;
    assert_eq!(after, dark, "what was set, and the defaults for the rest");
    // Set replaces, reset puts the default back, and resetting what is not stored does
    // nothing.
    let light = UserSettings {
        theme: Theme::Light,
        ..UserSettings::default()
    };
    let after = set(json!({ "theme": "light", "density": null, "haptics": null })).await;
    assert_eq!(after, light);
    assert_eq!(settings(&other).await, UserSettings::default(), "their own");

    // An entry of the bag with the name of a setting is another thing.
    let of_the_client = patch_of(&[("theme", "of-the-client")], &[]);
    let entries = test.patch_client_state(&one, &of_the_client).await.unwrap();
    assert_eq!(entries, of_the_client.updated_fields);
    assert_eq!(settings(&one).await, light, "untouched by the bag");
    let after = set(json!({ "theme": null })).await;
    assert_eq!(after, UserSettings::default(), "the setting is reset");
    let entries = test.get_client_state(&one).await.unwrap();
    assert_eq!(entries, of_the_client.updated_fields, "and the bag is not");

    // Neither is stored for a user that does not exist, and the refusal says so.
    let nobody = new_id();
    let change = settings_patch(json!({ "theme": "dark" }));
    let of_settings = test.patch_user_settings(&nobody, &change).await.map(drop);
    let of_state = test.patch_client_state(&nobody, &of_the_client).await;
    for refused in [of_settings, of_state.map(drop)] {
        let error = refused.expect_err("there is no such user");
        assert!(
            matches!(&error, StoreError::UserNotFound(user) if *user == nobody),
            "got {error:?}"
        );
    }
    assert_eq!(settings(&nobody).await, UserSettings::default());
    assert_eq!(test.get_client_state(&nobody).await.unwrap(), bag(&[]));
}

/// The bag of client state holds a bounded number of entries. A change that would leave
/// more is refused whole; replacing and removing entries of a full bag still works.
#[tokio::test]
async fn the_bag_of_client_state_is_bounded() {
    let test = common::setup().await;
    let user = common::user(&test, "collector").await;
    let limit = CLIENT_STATE_MAX_ENTRIES;
    let entries = |range: std::ops::Range<usize>| ClientStatePatch {
        updated_fields: range
            .map(|index| (format!("entry-{index:03}"), "v".to_owned()))
            .collect(),
        ..ClientStatePatch::default()
    };
    let full = test.patch_client_state(&user, &entries(0..limit)).await;
    let full = full.expect("as many entries as the bag holds");
    assert_eq!(full.len(), limit, "the bag is full");

    let one_more = entries(limit - 1..limit + 1);
    let error = test.patch_client_state(&user, &one_more).await.unwrap_err();
    assert!(
        matches!(error, StoreError::TooManyClientStateEntries { limit: said } if said == limit),
        "got {error:?}"
    );
    let stored = test.get_client_state(&user).await.unwrap();
    assert_eq!(stored, full, "nothing of the refused change was stored");

    // Replacing an entry, and adding one while removing another, fit.
    let mut swap = entries(limit..limit + 1);
    let replaced = patch_of(&[("entry-000", "replaced")], &["entry-001"]);
    swap.updated_fields.extend(replaced.updated_fields);
    swap.deleted_fields = replaced.deleted_fields;
    let swapped = test.patch_client_state(&user, &swap).await;
    let swapped = swapped.expect("as many entries as before");
    assert_eq!(swapped.len(), limit, "still full");
    assert_eq!(swapped["entry-000"], "replaced");
    assert!(!swapped.contains_key("entry-001"), "removed");

    // Settings are not entries of the bag: a full bag does not keep them out.
    let dark = settings_patch(json!({ "theme": "dark" }));
    let settings = test.patch_user_settings(&user, &dark).await.unwrap();
    assert_eq!(settings.theme, Theme::Dark, "as it was set");
}

// -- accounts without an address of their own --------------------------------------------

/// An account without an address of its own (one made through a provider) holds no
/// place among the addresses: there are as many as there are, and no lookup by address
/// finds one, not even by the empty address. The others stay one to an address.
#[tokio::test]
async fn an_empty_address_is_nobody_s_and_taken_by_none() {
    let test = common::setup().await;
    for name in ["no-address-1", "no-address-2"] {
        create_user(&test, user_of(name, "")).await;
    }
    not_found(test.get_user_by_email("").await);
    create_user(&test, user_of("with-address", "kept@example.com")).await;
    let error = refused(&test, user_of("same-address", "KEPT@example.com")).await;
    assert!(
        matches!(error, StoreError::Conflict(Taken::Email)),
        "got {error:?}"
    );
}

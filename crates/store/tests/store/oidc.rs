//! Signing in through a provider: two first sign-ins at once of an account already
//! known to the issuer.

use std::time::Duration;

use fvoci_model::{Session, User, WorkspaceRole, new_id};
use fvoci_store::{
    Identity, LinkRefusal, LinkingSession, Making, NewLink, OidcAccount, OidcRefusal, Removal,
    SessionTaken, Signup, SignupLookup, SignupStart, Store, StoreError, StoredProvider,
    SuspensionAction, SuspensionOutcome, Taken, Tenant, Unlinked,
};
use sqlx::Connection as _;

use crate::calls::{read, run};
use crate::common::{self, TestStore};
use crate::rows::users;

/// The provider of the sign-ins of these tests, and who it vouches for.
pub(crate) const ISSUER: &str = "https://idp.example.com";
const SUBJECT: &str = "existing-identity";

/// The identity of the subject at the provider of these tests.
const fn at_idp(subject: &str) -> Identity<'_> {
    Identity {
        issuer: ISSUER,
        subject,
    }
}

/// The provider as an administrator sets it: switched on, and letting in who it vouches for.
fn provider() -> StoredProvider {
    StoredProvider {
        id: String::new(),
        org_id: String::new(),
        issuer: ISSUER.to_owned(),
        client_id: "fvoci".to_owned(),
        sealed_client_secret: String::new(),
        auto_join: true,
        enabled: true,
        created_at: 0,
        updated_at: 0,
        sso_required: false,
        revision: 0,
    }
}

/// [`provider`], whose organization takes only sessions made through it.
fn enforcing() -> StoredProvider {
    StoredProvider {
        sso_required: true,
        ..provider()
    }
}

async fn set(store: &Store, provider: &StoredProvider) -> StoredProvider {
    let stored = store.put_oidc_provider(provider).await;
    stored.expect("the provider is stored")
}

/// Sets the provider if what is there is still as it was `read`.
async fn set_as_read(
    store: &Store,
    provider: &StoredProvider,
    read: Option<&StoredProvider>,
) -> Option<StoredProvider> {
    let actor = new_id();
    let put = store.put_oidc_provider_as_read(provider, read, &actor, Duration::ZERO);
    put.await.expect("asked").map(|put| put.provider)
}

async fn held(store: &Store) -> Option<StoredProvider> {
    store.oidc_provider().await.expect("read")
}

async fn remove(store: &Store) -> Removal {
    let removed = store.delete_oidc_provider(&new_id()).await;
    removed.expect("asked")
}

async fn release(store: &Store) -> Option<StoredProvider> {
    let released = store.release_sso_by_operator(None).await;
    released.expect("asked")
}

/// An account the provider's identity names, its password hash, and the provider of
/// the organization: the identifier of each.
pub(crate) async fn known_account_and_provider(test: &Store) -> (String, String, String) {
    let account = common::user(&test.scoped(Tenant::Unset), SUBJECT).await;
    let verify = format!("UPDATE users SET email_verified_at = created_at WHERE id = '{account}'");
    run(&test.system(), verify).await;
    let password_hash = password_hash_of(test, &account).await;
    let added = test.add_identity(&account, at_idp(SUBJECT), "").await;
    added.expect("the account's identity");
    let provider = set(test, &provider()).await.id;
    (account, password_hash, provider)
}

async fn password_hash_of(store: &Store, user_id: &str) -> String {
    let account = store.get_user_by_id(user_id).await;
    account.expect("the account").password_hash
}

/// The account of [`known_account_and_provider`], as the provider lets it in.
fn known<'a>(user_id: &'a str, hash: &'a str, proved_email: Option<&'a str>) -> OidcAccount<'a> {
    OidcAccount::Known {
        user_id,
        password_hash: hash,
        identity: at_idp(SUBJECT),
        proved_email,
    }
}

/// One sign-in through the provider, as `revision` of it was read, ending in the account:
/// what `App::let_in` stores.
async fn sign_in(
    store: &Store,
    (provider_id, revision): (&str, i64),
    account: OidcAccount<'_>,
    token_digest: &str,
) -> Result<Result<bool, OidcRefusal>, StoreError> {
    let mut session = Session {
        id: new_id(),
        created_at: 1,
        expires_at: i64::MAX,
        ..Session::default()
    };
    store
        .finish_oidc_sign_in(provider_id, revision, account, &mut session, token_digest)
        .await
}

/// The end of a sign-in (`Store::finish_oidc_sign_in`) when an identity names an
/// existing account that is not yet in the organization. Two returns may both get that
/// answer. A PostgreSQL SHARE table lock lets their membership reads finish while both
/// inserts wait, making the order independent of sleeps or the speed of the machine.
#[tokio::test]
async fn concurrent_oidc_joins_of_one_account_both_succeed() {
    // In this test's database: the other tests' databases, copies of one template, have a
    // table of the same identifier.
    const WAITING: &str = "SELECT count(*) FROM pg_locks WHERE database = \
        (SELECT oid FROM pg_database WHERE datname = current_database()) \
        AND relation = 'organization_members'::regclass \
        AND mode = 'RowExclusiveLock' AND NOT granted";
    let test = common::setup().await;
    let (account, hash, provider) = known_account_and_provider(&test).await;
    let is_member = test.is_organization_member(&account).await;
    assert!(!is_member.expect("read"), "the account has not joined yet");
    let join = || {
        let (store, provider) = (test.store.clone(), provider.clone());
        let (account, hash) = (account.clone(), hash.clone());
        tokio::spawn(async move {
            let account = known(&account, &hash, None);
            sign_in(&store, (&provider, 1), account, &new_id()).await
        })
    };

    let mut connection = common::connect_past_the_store(&test.database_connection()).await;
    let mut held = connection.begin().await.expect("a test transaction");
    let lock = sqlx::query("LOCK TABLE organization_members IN SHARE MODE");
    let locked = lock.execute(&mut *held).await;
    locked.expect("membership inserts wait");
    let (one, two) = (join(), join());
    let both_wait = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let waiting = sqlx::query_scalar::<_, i64>(WAITING);
            let waiting = waiting.fetch_one(&mut *held).await;
            if waiting.expect("the waiting inserts are observed") >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let both_wait = both_wait.await;
    let committed = held.commit().await;
    committed.expect("both membership inserts may proceed");
    both_wait.expect("both callbacks reached their first membership insert");

    let mut joined = Vec::new();
    for sign_in in [one, two] {
        let let_in = sign_in.await.expect("the callback task completes");
        joined.push(let_in.expect("a valid callback succeeds").expect("let in"));
    }
    joined.sort_unstable();
    assert_eq!(joined, [false, true], "exactly one call newly joins it");
    // In the organization: the account is a member of its own space besides.
    let org = &test.org_id;
    let rows = format!("SELECT 'in' FROM organization_members WHERE org_id = '{org}'");
    let rows = read(&test.system(), rows).await;
    assert_eq!(rows, ["in"], "one organization membership");
    let sessions = test.count_rows("sessions").await.expect("counted");
    assert_eq!(sessions, 2, "a session for each sign-in");
}

/// A change of the provider decided from what was read is stored only if the provider
/// is still as it was read: another change of the same provider meanwhile (its secret,
/// within the same millisecond as often as not) makes it read again. Without one, it is
/// stored.
#[tokio::test]
async fn a_change_of_the_provider_made_from_an_old_reading_is_not_stored() {
    let test = common::setup().await;
    let named = |client_id: &str| StoredProvider {
        client_id: client_id.to_owned(),
        ..provider()
    };
    let first = set_as_read(&test, &named("first"), None).await;
    let first = first.expect("none was there, as read");
    // Read by one request; changed by another meanwhile, within the same millisecond
    // as often as not: the time of the change is later all the same.
    let sealed = StoredProvider {
        sealed_client_secret: "a secret".to_owned(),
        ..named("first")
    };
    let later = set(&test, &sealed).await;
    assert_eq!(later.id, first.id, "the same provider");
    let (then, now) = (first.updated_at, later.updated_at);
    assert!(now > then, "{now} after {then}");

    let stale = set_as_read(&test, &named("second"), Some(&first)).await;
    assert!(stale.is_none(), "not stored from an old reading");
    assert!(
        held(&test).await.as_ref() == Some(&later),
        "the change stays"
    );
    let fresh = set_as_read(&test, &named("third"), Some(&later)).await;
    assert!(fresh.is_some(), "stored from the reading of what is there");
    let none_read = set_as_read(&test, &named("fourth"), None).await;
    assert!(none_read.is_none(), "one was there, not none");
}

/// A provider removed after a change of it was read does not come back: the change,
/// decided from the reading before the removal, is not stored; nor when the provider was
/// set again meanwhile, at whatever time, as it is another. (That a removal and a
/// change are one after the other, not interleaved, is the lock's; this test runs them
/// one after the other.)
#[tokio::test]
async fn a_removed_provider_is_not_brought_back_by_a_change_read_before() {
    let test = common::setup().await;
    let off = StoredProvider {
        enabled: false,
        ..provider()
    };
    let read = set(&test, &off).await;
    let removed = remove(&test).await;
    assert!(
        matches!(&removed, Removal::Removed { provider, .. } if provider == &read),
        "as it was read"
    );
    assert_eq!(set_as_read(&test, &off, Some(&read)).await, None);
    assert_eq!(held(&test).await, None, "still removed");
    // Set again, by another request; the reading of the one removed has, at worst,
    // the time of the new one (the same millisecond, or the clock went back).
    let again = set(&test, &off).await;
    assert_ne!(again.id, read.id, "another provider");
    let of_the_removed = StoredProvider {
        updated_at: again.updated_at,
        ..read
    };
    let change = set_as_read(&test, &off, Some(&of_the_removed)).await;
    assert_eq!(change, None);
}

/// The provider an organization takes no other session than stays: its removal is
/// refused, until the organization is released, which leaves the provider as it was
/// but for that, under a later time.
#[tokio::test]
async fn an_enforced_provider_is_not_removed_until_it_is_released() {
    let test = common::setup().await;
    assert_eq!(remove(&test).await, Removal::NoneThere);
    assert_eq!(release(&test).await, None);
    let enforced = set(&test, &enforcing()).await;
    assert!(enforced.sso_required);
    assert_eq!(remove(&test).await, Removal::Enforced);
    assert_eq!(held(&test).await.as_ref(), Some(&enforced), "as it was");

    let released = release(&test).await.expect("it was enforced");
    let (then, now) = (enforced.updated_at, released.updated_at);
    assert!(now > then, "another state of it: {now} after {then}");
    let but_for_that = StoredProvider {
        sso_required: false,
        updated_at: now,
        ..enforced
    };
    assert_eq!(released, but_for_that, "nothing else of it changed");
    assert_eq!(release(&test).await, None, "nothing left to release");
    let removed = remove(&test).await;
    assert!(
        matches!(&removed, Removal::Removed { provider, .. } if provider == &released),
        "the provider as released"
    );
}

/// What a session must be made through to open an organization is answered to who has
/// a place in it, by the organization or by a workspace of it, and to nobody else; and
/// only while the organization takes no other session.
#[tokio::test]
async fn the_required_provider_is_told_to_who_has_a_place_in_the_organization() {
    let test = common::setup().await;
    let member = common::user(&test, "member").await;
    let [guest, stranger] = users(&test.scoped(Tenant::Unset), ["guest", "stranger"]).await;
    let guest_of = test.add_workspace_member(&test.workspace_id, &guest, WorkspaceRole::Guest);
    guest_of.await.expect("no member of the organization");
    let required = async |user_id: &str, org_id: &str| {
        let required = test.required_provider_for(user_id, org_id).await;
        required.expect("asked")
    };
    let entered = async |user_id: &str| {
        let access = test.resolve_workspace(user_id, &test.workspace_id).await;
        access.expect("asked").map(|access| match access.takes {
            SessionTaken::Any => None,
            SessionTaken::Through(provider) => Some(provider),
            SessionTaken::WithPassword => panic!("an organization takes no password alone"),
        })
    };
    // The user's own space is listed last, and asks for no provider ever.
    let listed = async |user_id: &str, making| {
        let workspaces = test.workspaces_of_user(user_id, making).await;
        let workspaces = workspaces.expect("listed").into_iter();
        let asks = workspaces.map(|workspace| workspace.sso_required);
        asks.collect::<Vec<bool>>()
    };
    let password = Making::with_password;

    let open = set(&test, &provider()).await;
    assert_eq!(required(&member, &test.org_id).await, None);
    assert_eq!(entered(&member).await, Some(None));
    assert_eq!(listed(&member, password()).await, [false, false]);

    let enforced = set(&test, &enforcing()).await;
    assert_eq!(open.id, enforced.id, "the same provider");
    let ours = Some(enforced.id);
    for (user_id, told, at_the_door, lists) in [
        (&member, &ours, Some(&ours), &[true, false][..]),
        (&guest, &ours, Some(&ours), &[true, false]),
        (&stranger, &None, None, &[false]),
    ] {
        assert_eq!(&required(user_id, &test.org_id).await, told);
        assert_eq!(entered(user_id).await.as_ref(), at_the_door);
        assert_eq!(listed(user_id, password()).await, lists);
    }
    let ours = Making::through(ours.as_deref().expect("a provider"));
    assert_eq!(listed(&member, ours).await, [false, false]);
    let anothers = new_id();
    let anothers = listed(&member, Making::through(&anothers)).await;
    assert_eq!(anothers, [true, false], "made through another provider");
    let elsewhere = required(&member, &new_id()).await;
    assert_eq!(elsewhere, None, "an organization that is not there");
}

/// Taking no other session is switched on, from a reading of the provider, while the
/// provider is removed: whichever comes first, the organization is never left taking
/// only the sessions of a provider that is gone. Either the removal was refused and the
/// provider is there, enforcing; or the provider is gone and the change, read before,
/// stored nothing.
#[tokio::test]
async fn enforcing_and_removing_at_once_leave_no_organization_without_its_provider() {
    let test = common::setup().await;
    for round in 0..12 {
        let read = set(&test, &provider()).await;
        let store = test.store.clone();
        let enforcing =
            tokio::spawn(async move { set_as_read(&store, &enforcing(), Some(&read)).await });
        let store = test.store.clone();
        let removing = tokio::spawn(async move { remove(&store).await });
        let enforced = enforcing.await.expect("joined");
        let removal = removing.await.expect("joined");
        let left = held(&test).await;
        match removal {
            Removal::Enforced => {
                assert!(enforced.is_some(), "round {round}: switched on first");
                let holds = left.is_some_and(|left| left.sso_required);
                assert!(holds, "round {round}: the provider is there, and holds");
            }
            Removal::Removed { .. } => {
                assert_eq!(enforced, None, "round {round}: nothing to switch it on for");
                assert_eq!(left, None, "round {round}: removed");
            }
            Removal::NoneThere => panic!("round {round}: there was a provider"),
        }
        // For the next round.
        release(&test).await;
        remove(&test).await;
    }
}

/// A session of `user_id` under the token digest `digest`, made at 1,000 and ending at
/// 2,000: its identifier.
async fn session_of(test: &TestStore, user_id: &str, digest: &str) -> String {
    let session = Session {
        id: new_id(),
        user_id: user_id.to_owned(),
        created_at: 1_000,
        expires_at: 2_000,
        ..Session::default()
    };
    let hash = password_hash_of(test, user_id).await;
    let made = test.create_session(&session, digest, &hash).await;
    assert!(made.expect("stored"), "the session is made");
    session.id
}

/// The session as the browser brings it back under its token, while it is good.
const fn good<'a>(session_id: &'a str, token_digest: &'a str) -> LinkingSession<'a> {
    LinkingSession {
        session_id,
        token_digest,
        now: 1_500,
        idle_since: 0,
    }
}

/// The subject and the address of each identity of the account.
async fn tied_to(test: &TestStore, user_id: &str) -> Vec<(String, String)> {
    let tied = test.identities_of_user(user_id).await.expect("read");
    let tied = tied.into_iter();
    tied.map(|one| (one.subject, one.email)).collect()
}

/// A sign-in to link ties the identity to the account of the session it was started
/// from, if that session came back under its token and is still good, and the provider
/// is still the one, switched on. An identity that is another account's is refused,
/// and one that is the account's already is left as it is.
#[tokio::test]
async fn a_link_ties_an_identity_to_the_account_of_a_session_that_is_still_good() {
    let test = common::setup().await;
    let [user, other] = users(&test, ["linker", "other"]).await;
    let provider_id = set(&test, &provider()).await.id;
    let session = session_of(&test, &user, "digest").await;
    let good = good(&session, "digest");
    let attempt = async |provider_id: &str, link: LinkingSession<'_>, subject: &str| {
        let linked =
            test.finish_oidc_link(provider_id, link, at_idp(subject), "Linker@Example.com");
        let linked = linked.await.expect("asked");
        linked.map(|linked| (linked.user_id, linked.newly))
    };
    let subject = "linker-there";

    let past_its_end = LinkingSession { now: 2_000, ..good };
    let idle_too_long = LinkingSession {
        idle_since: 1_000,
        ..good
    };
    let under_another_token = LinkingSession {
        token_digest: "another digest",
        ..good
    };
    for (link, what) in [
        (under_another_token, "another token"),
        (past_its_end, "past its end"),
        (idle_too_long, "idle too long"),
    ] {
        let refused = attempt(&provider_id, link, subject).await;
        assert_eq!(refused, Err(LinkRefusal::SessionEnded), "{what}");
    }
    let refused = attempt(&new_id(), good, subject).await;
    assert_eq!(refused, Err(LinkRefusal::ProviderGone), "another provider");
    assert_eq!(tied_to(&test, &user).await, [], "nothing tied");

    for newly in [true, false] {
        let linked = attempt(&provider_id, good, subject).await;
        assert_eq!(linked, Ok((user.clone(), newly)));
    }
    let theirs = test.add_identity(&other, at_idp("other-there"), "").await;
    theirs.expect("the other account's identity");
    let of_another = attempt(&provider_id, good, "other-there").await;
    assert_eq!(of_another, Err(LinkRefusal::IdentityTaken));
    let tied = (subject.to_owned(), "Linker@Example.com".to_owned());
    assert_eq!(tied_to(&test, &user).await, [tied]);
}

/// An identity is tied to the account whose own address the provider vouches for, in
/// whatever letters, and to no other: not by another address, another account's, or
/// none. One that is the account's already is that still, whatever address comes.
#[tokio::test]
async fn a_link_ties_only_the_identity_of_the_accounts_own_address() {
    let test = common::setup().await;
    let [user, _] = users(&test, ["linker", "other"]).await;
    let provider_id = set(&test, &provider()).await.id;
    let session = session_of(&test, &user, "digest").await;
    let another = Err(LinkRefusal::AnotherAddress);
    for (address, expected, tied) in [
        ("somebody@elsewhere.example", another, 0),
        ("other@example.com", another, 0),
        ("", another, 0),
        ("LINKER@example.com", Ok(true), 1),
        // The account's already.
        ("somebody@elsewhere.example", Ok(false), 1),
    ] {
        let good = good(&session, "digest");
        let linked = test.finish_oidc_link(&provider_id, good, at_idp("linker-there"), address);
        let linked = linked.await.expect("asked").map(|linked| linked.newly);
        assert_eq!(linked, expected, "{address:?}");
        assert_eq!(tied_to(&test, &user).await.len(), tied, "{address:?}");
    }
}

/// An account without a password keeps its last identity, also when two of them are
/// removed at once: one removal sees what the other left. An account with a password
/// loses any, and an identity that is not the account's is not removed.
#[tokio::test]
async fn the_last_identity_of_an_account_without_a_password_is_not_removed() {
    let test = common::setup().await;
    let [user, other] = users(&test, ["without-password", "other"]).await;
    let [first, second] =
        ["https://one.example.com", "https://two.example.com"].map(|issuer| Identity {
            issuer,
            subject: "there",
        });
    for round in 0..8 {
        for identity in [first, second] {
            // Tied anew, or still there from the round before.
            match test.add_identity(&user, identity, "").await {
                Ok(()) | Err(StoreError::Conflict(_)) => {}
                Err(error) => panic!("an identity is tied: {error}"),
            }
        }
        let removing = |identity: Identity<'static>| {
            let (store, user) = (test.store.clone(), user.clone());
            tokio::spawn(async move { store.unlink_identity(&user, "", identity).await })
        };
        let (one, two) = (removing(first), removing(second));
        let mut outcomes = [
            one.await.expect("joined").expect("asked"),
            two.await.expect("joined").expect("asked"),
        ];
        outcomes.sort_by_key(|outcome| !matches!(outcome, Unlinked::Removed(_)));
        let left = tied_to(&test, &user).await.len();
        assert!(
            matches!(outcomes, [Unlinked::Removed(_), Unlinked::LastWayIn]) && left == 1,
            "round {round}: one goes and the last stays"
        );
    }
    let not_theirs = test.unlink_identity(&other, "", first).await;
    assert_eq!(not_theirs.expect("asked"), Unlinked::NotTied);
    let changed = test.unlink_identity(&user, "another hash", first).await;
    assert_eq!(changed.expect("asked"), Unlinked::AccountChanged);
}

/// Two accounts link one identity at once: it is tied to one of them, the other is
/// told it is taken, and neither transaction is left half done. A provider that is
/// switched off ties nothing.
#[tokio::test]
async fn one_identity_linked_by_two_accounts_at_once_is_tied_to_one() {
    let test = common::setup().await;
    let provider_id = set(&test, &provider()).await.id;
    // Each as the provider would know it: by the address of its own account.
    let link_as = async |name: String, subject: String| {
        let user = common::user(&test, &name).await;
        let session = session_of(&test, &user, &name).await;
        let (store, provider_id) = (test.store.clone(), provider_id.clone());
        let linking = tokio::spawn(async move {
            let (link, address) = (good(&session, &name), format!("{name}@example.com"));
            let linked = store.finish_oidc_link(&provider_id, link, at_idp(&subject), &address);
            linked.await.expect("asked").map(|linked| linked.user_id)
        });
        (user, linking)
    };
    for round in 0..8 {
        let subject = format!("contested-{round}");
        let (one, first) = link_as(format!("first-{round}"), subject.clone()).await;
        let (two, second) = link_as(format!("second-{round}"), subject).await;
        let outcomes = (first.await.expect("joined"), second.await.expect("joined"));
        let tied = (
            tied_to(&test, &one).await.len(),
            tied_to(&test, &two).await.len(),
        );
        let taken = Err(LinkRefusal::IdentityTaken);
        if outcomes.0.is_ok() {
            assert_eq!((outcomes, tied), ((Ok(one), taken), (1, 0)), "{round}");
        } else {
            assert_eq!((outcomes, tied), ((taken, Ok(two)), (0, 1)), "{round}");
        }
    }
    let off = StoredProvider {
        enabled: false,
        ..provider()
    };
    set(&test, &off).await;
    let (_, late) = link_as("late".to_owned(), "late".to_owned()).await;
    let late = late.await.expect("joined");
    assert_eq!(late, Err(LinkRefusal::ProviderGone), "switched off");
}

/// A registration that waits for its address to be confirmed.
async fn wait(test: &Store, username: &str, email: &str, now: i64, start: SignupStart) {
    let mut waiting = Signup {
        id: new_id(),
        username: username.to_owned(),
        email: email.to_owned(),
        custom_name: String::new(),
        password_hash: "hash".to_owned(),
        language: String::new(),
        start,
        browser_hash: String::new(),
        created_at: now,
        expires_at: i64::MAX,
        terms_version: None,
        privacy_version: None,
        consented_at: None,
        age_confirmed: false,
    };
    let unset = test.scoped(Tenant::Unset);
    let waits = unset.create_signup(&mut waiting, None, now, None, None);
    waits.await.expect("it waits");
}

async fn still_waits(test: &Store, username: &str, now: i64) {
    let live = test.live_signup(SignupLookup::Username(username), now);
    let live = live.await.expect("read");
    assert!(live.is_some(), "the registration of {username} stays");
}

/// A first sign-in at an address that is an account's own by the time it is stored (a
/// registration at it was confirmed while the person was at the provider) makes no
/// second account; a registration that no link of the organization made is not the
/// provider's to remove.
#[tokio::test]
async fn a_first_sign_in_makes_no_second_account_and_removes_no_registration_of_its_own() {
    let test = common::setup().await;
    let (_, _, provider) = known_account_and_provider(&test).await;
    let first_sign_in = async |username: &str, email: &str| {
        let mut user = User {
            id: new_id(),
            username: username.to_owned(),
            ..User::default()
        };
        let account = OidcAccount::New {
            user: &mut user,
            identity: at_idp("a-newcomer"),
            provider_email: email,
        };
        sign_in(&test, (&provider, 1), account, &new_id()).await
    };

    // The account of `known_account_and_provider` has this address as its own.
    let refused = first_sign_in("newcomer", "Existing-Identity@example.com").await;
    assert!(
        matches!(refused, Err(StoreError::Conflict(Taken::Email))),
        "the address is an account's: {refused:?}"
    );
    crate::calls::not_found(test.get_user_by_username("newcomer").await.map(|_| ()));

    // A registration of its own waits at another address: no link of this
    // organization made it, and the provider's word does not reach it. The newcomer
    // is let in beside it, and it holds its name.
    let theirs = SignupStart::Organization("Theirs".to_owned());
    wait(&test, "founder", "newcomer@example.com", 1_000, theirs).await;
    let taken = first_sign_in("Founder", "x@example.com").await;
    assert!(
        matches!(taken, Err(StoreError::Conflict(Taken::Username))),
        "its name is held: {taken:?}"
    );
    let joined = first_sign_in("newcomer", "NEWCOMER@example.com").await;
    assert_eq!(joined.expect("stored"), Ok(true), "let in");
    still_waits(&test, "founder", 1_000).await;
}

/// A processing-suspended known OIDC account may still sign in, also through a provider that
/// lets nobody in anew (`auto_join = false`), so statutory `GET /users/me/personal-data` and
/// `POST /users/me/deletion` remain reachable. It MUST NOT become a member of the
/// organization, whatever the provider lets in, or discard pending invited signups at its
/// address; a live account that is no member is refused with `OidcRefusal::JoinClosed`.
#[tokio::test]
async fn suspended_oidc_user_signs_in_without_auto_join_or_discarding_pending_signup() {
    let test = common::setup().await;
    let (account, hash, open) = known_account_and_provider(&test).await;
    let (now, email) = (2_000, "suspended-oidc@example.com");
    let inviter = common::user(&test, "oidc_inviter").await;
    let workspace = common::workspace(&test).await;
    common::works_in(&test, &workspace, &inviter).await;
    let link = NewLink {
        workspace_id: &workspace,
        guest_of: None,
        token_hash: "an invitation",
        created_by: &inviter,
        now,
        expires_at: i64::MAX,
        max_uses: Some(5),
        mailed: None,
    };
    let link = test.create_invitation(&link).await;
    let by_link = SignupStart::Invitation {
        id: link.expect("invitation created").id,
        org_id: test.org_id.clone(),
    };
    wait(&test, "waiting_oidc_invitee", email, now, by_link).await;

    let closed = StoredProvider {
        auto_join: false,
        ..provider()
    };
    let closed = set(&test, &closed).await;
    assert_eq!(closed.id, open, "the same provider");
    let through_closed = (closed.id.as_str(), closed.revision);
    let live = sign_in(&test, through_closed, known(&account, &hash, None), "live").await;
    assert_eq!(live.expect("asked"), Err(OidcRefusal::JoinClosed));

    let admin = format!("UPDATE users SET is_admin = true WHERE id = '{inviter}'");
    run(&test, admin).await;
    let reason = "PIPA Art 37 suspension";
    let suspend = SuspensionAction::Suspend { reason };
    let suspended = test.operator_set_processing_suspended(&account, suspend, now, None);
    let suspended = suspended.await.expect("asked");
    assert!(
        matches!(suspended, SuspensionOutcome::Applied(_)),
        "expected suspension to apply, got {suspended:?}"
    );

    for (auto_join, proved_email) in [(false, None), (true, Some(email))] {
        let through = StoredProvider {
            auto_join,
            ..provider()
        };
        let through = set(&test, &through).await;
        let (through, digest) = ((&*through.id, through.revision), new_id());
        let as_known = known(&account, &hash, proved_email);
        let joined = sign_in(&test, through, as_known, &digest).await;
        assert_eq!(joined.expect("asked"), Ok(false), "without joining");
        let session = test.get_session(&digest, now, 0).await;
        let session = session.expect("a session of the suspended account");
        assert_eq!(session.user_id, account);
        assert!(session.processing_suspended_at.is_some(), "and it says so");
        let role = test.org_role_of_user(&account, &test.org_id).await;
        assert_eq!(role.expect("read"), None, "auto_join: {auto_join}");
        still_waits(&test, "waiting_oidc_invitee", now).await;
    }
}

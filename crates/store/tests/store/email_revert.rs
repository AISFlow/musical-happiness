//! The link mailed to the address an account had, which gives it back: made by a
//! confirmed change, used once, ended by nothing but its use, its time, a link before
//! it that is used, and the erasing of the account; while it stands its address is the
//! account's; and using it ends the account's sessions and locks its password.

use std::ops::Deref;
use std::time::Duration;

use fvoci_model::{Session, User, new_id};
use fvoci_store::{
    CarryOver, ConfirmedPassword, DeletionAsking, EMAIL_REVERT_LIFETIME_MILLIS, EmailReverted,
    Erasing, ErasureStart, HeldSignIn, Identity, LinkingSession, PasskeyAdded, PasskeyUse,
    ProviderPut, SIGNUP_LIFETIME_MILLIS, Signup, SignupStart, StoreError, StoredProvider, Taken,
    Unlinked,
};

use crate::calls::run;
use crate::common::{self, TestStore};

mod passkey_races;

const T0: i64 = 1_000_000;
const HASH: &str = "hash";
const ISSUER: &str = "https://idp.example.test";
/// The address Ada's account is moved to.
const NEW: &str = "ada@new.example.test";

/// A store with accounts whose addresses change.
struct Accounts(TestStore);

impl Deref for Accounts {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.0
    }
}

impl Accounts {
    /// The store, with a first account (an administrator) and Ada's.
    async fn start() -> (Self, User) {
        let accounts = Self(common::setup().await);
        accounts.account("first").await;
        let ada = accounts.account("ada").await;
        (accounts, ada)
    }

    async fn account(&self, name: &str) -> User {
        let mut user = User {
            id: new_id(),
            username: name.to_owned(),
            email: format!("{name}@old.example.test"),
            password_hash: HASH.to_owned(),
            ..User::default()
        };
        self.create_user(&mut user).await.expect("an account");
        user
    }

    async fn user(&self, user: &User) -> User {
        let user = self.get_user_by_id(&user.id).await;
        user.expect("the account")
    }

    /// Asks to move the account to `email`, with the password it has: whether it waits.
    async fn ask(&self, user: &User, email: &str, now: i64) -> bool {
        let asked = self.ask_email_change(&user.id, HASH, email, now, None);
        asked.await.expect("asked")
    }

    /// Moves the account to `email` by a confirmed change at `now`, whose link back to the
    /// address before is stored under `back`.
    async fn moved(&self, user: &User, email: &str, back: &str, now: i64) {
        let is_moved = self.moves(user, email, back, now).await;
        assert!(is_moved, "the account has {email}");
    }

    /// Whether a confirmed change moves the account to `email`.
    async fn moves(&self, user: &User, email: &str, back: &str, now: i64) -> bool {
        let link = format!("to {email}");
        let is_asked = self.ask(user, email, now).await;
        assert!(is_asked, "the account waits for {email}");
        let renewed = self.renew_email_change_link(&user.id, email, &link, now);
        assert!(renewed.await.expect("asked"), "the change has a link");
        let confirmed = self.confirm_email_change(&link, back, now, None).await;
        confirmed.expect("asked").is_some()
    }

    /// Uses the link back.
    async fn revert(&self, back: &str, now: i64) -> Option<EmailReverted> {
        let used = self.revert_email_change(back, now, None).await;
        used.expect("used").map(|revert| revert.reverted)
    }

    /// How many links back stand.
    async fn links(&self) -> i64 {
        self.count_rows("email_reverts").await.expect("counted")
    }

    /// Stores a session under the digest, if this is the account's password.
    async fn signs_in(&self, session: &Session, digest: &str, hash: &str) -> bool {
        let stored = self.create_session(session, digest, hash).await;
        stored.expect("asked")
    }

    /// A session of the account made with its password.
    async fn session(&self, user: &User, digest: &str) -> Session {
        let session = Session {
            id: new_id(),
            user_id: user.id.clone(),
            created_at: T0,
            expires_at: T0 * 1_000,
            ..Session::default()
        };
        let is_stored = self.signs_in(&session, digest, HASH).await;
        assert!(is_stored, "a session is made with the password");
        session
    }

    async fn has_session(&self, digest: &str, now: i64) -> bool {
        self.get_session(digest, now, 0).await.is_ok()
    }

    /// Mails a link to set a new password to the address, which is the account's.
    async fn mail_reset(&self, user: &User, email: &str, now: i64) {
        let stored = self.create_password_reset(&user.id, email, "reset", now);
        assert!(stored.await.expect("asked"), "it is the account's address");
    }

    /// Whether the link that was mailed sets the new password.
    async fn resets(&self, hash: &str, now: i64) -> bool {
        let reset = self.consume_password_reset("reset", hash, now).await;
        reset.expect("asked").is_some()
    }

    /// Ties an identity of [`ISSUER`] to the account at that time.
    async fn tie(&self, user: &User, subject: &str, email: &str, at: i64) {
        let tied = self.add_identity_at(&user.id, identity(subject), email, at);
        tied.await.expect("tied");
    }

    /// Ties an identity through a sign-in that the session began.
    async fn link(&self, session: (&Session, &str), subject: &str, email: &str, now: i64) {
        let provider = self.put_oidc_provider(&oidc_provider(ISSUER)).await;
        let link = LinkingSession {
            session_id: &session.0.id,
            token_digest: session.1,
            now,
            idle_since: 0,
        };
        let provider = provider.expect("provider").id;
        let linked = self.finish_oidc_link(&provider, link, identity(subject), email);
        assert!(linked.await.expect("asked").is_ok(), "{subject} is linked");
    }

    /// The identities the account is tied to, in the order they were tied in.
    async fn subjects(&self, user: &User) -> Vec<String> {
        let tied = self.identities_of_user(&user.id).await;
        let tied = tied.expect("read").into_iter();
        tied.map(|one| one.subject).collect()
    }

    /// Whether the session proves the password it was made with again.
    async fn confirms(&self, user: &User, session: &Session, digest: &str, now: i64) -> bool {
        let confirmed = ConfirmedPassword {
            session_id: &session.id,
            user_id: &user.id,
            seen_password_hash: HASH,
        };
        let confirmed = self.confirm_session_password(confirmed, digest, now).await;
        confirmed.expect("asked")
    }

    /// Registers a passkey under the session.
    async fn add_key(
        &self,
        (user_id, session_id): (&str, &str),
        label: &str,
        now: i64,
    ) -> PasskeyAdded {
        let passkey = fvoci_store::PasskeyToAdd {
            user_id,
            session_id,
            fresh_sign_in_millis: 5 * 60 * 1000,
            credential_id: label.as_bytes(),
            public_key: &[1, 2, 3],
            algorithm: -7,
            sign_count: 0,
            backup_eligible: false,
            backed_up: false,
            transports: &[],
            label,
            now,
        };
        self.add_passkey(passkey, None).await.expect("asked")
    }

    /// The passkey that is registered under the session.
    async fn added_key(&self, of: (&str, &str), label: &str) -> String {
        match self.add_key(of, label, T0).await {
            PasskeyAdded::Added(passkey) => passkey.id,
            _ => panic!("{label} is added"),
        }
    }

    /// Proves the passkey to the session.
    async fn step_up(&self, (user_id, session_id): (&str, &str), passkey_id: &str, digest: &str) {
        let used = PasskeyUse {
            passkey_id,
            seen_count: 0,
            sign_count: 1,
            backed_up: false,
            now: T0,
        };
        let stepped = self.step_up_with_passkey(session_id, user_id, used, digest);
        assert!(stepped.await.expect("asked"), "stepped up");
    }
}

fn identity(subject: &str) -> Identity<'_> {
    Identity {
        issuer: ISSUER,
        subject,
    }
}

/// Leaves the account no address.
async fn without_address(accounts: &Accounts, user: &User) {
    let id = &user.id;
    let cleared = format!("UPDATE users SET email = '' WHERE id = '{id}'");
    assert_eq!(run(accounts, cleared).await, 1, "it has no address");
}

fn now_millis() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.expect("after the epoch").as_millis();
    now.try_into().expect("milliseconds")
}

/// A confirmed change leaves one link back to the address before, under its digest.
/// The link gives that address back once, and with it every session ends, the
/// password is locked, and the change that waited and the reset links go.
#[tokio::test]
async fn a_link_gives_the_address_before_back_once_and_ends_what_was_the_accounts() {
    let (accounts, ada) = Accounts::start().await;
    accounts.session(&ada, "ada's session").await;
    accounts.moved(&ada, NEW, "back", T0).await;
    assert_eq!(accounts.links().await, 1);
    // An account that had no address leaves no link.
    let bo = accounts.account("bo").await;
    without_address(&accounts, &bo).await;
    accounts
        .moved(&bo, "bo@new.example.test", "bo's back", T0)
        .await;
    assert_eq!(accounts.links().await, 1);

    // What waited and was mailed under the address that is the account's now.
    accounts.mail_reset(&ada, NEW, T0 + 1).await;
    assert!(accounts.ask(&ada, "ada@third.example.test", T0 + 1).await);

    assert_eq!(accounts.revert("no such link", T0 + 2).await, None);
    let reverted = EmailReverted {
        user_id: ada.id.clone(),
        username: ada.username.clone(),
        before: NEW.to_owned(),
        restored: Some(ada.email.clone()),
        unlinked_identities: 0,
        removed_passkeys: 0,
    };
    assert_eq!(accounts.revert("back", T0 + 2).await, Some(reverted));
    let now = accounts.user(&ada).await;
    assert_eq!(now.email, ada.email, "the address before is the account's");
    assert_eq!(now.password_locked_at, Some(T0 + 2), "locked as it is used");
    assert!(now.password_hash == HASH, "and kept");
    assert!(!accounts.has_session("ada's session", T0 + 3).await);
    let waiting = accounts.email_change_of(&ada.id, T0 + 3).await;
    assert_eq!(waiting.expect("read"), None, "the change that waited ended");
    assert!(
        !accounts.resets("a hash", T0 + 3).await,
        "the reset link ended"
    );
    assert_eq!(accounts.revert("back", T0 + 3).await, None, "used once");
    assert_eq!(accounts.links().await, 0);
}

/// Of the links of an account, the one used ends those made after it, also at the same
/// moment, and leaves those made before: whoever moved the address on cannot end the
/// link to the address before theirs by using their own.
#[tokio::test]
async fn a_link_ends_the_links_made_after_it_and_leaves_those_before() {
    let (accounts, ada) = Accounts::start().await;
    // A, then B, C and D, all at one moment.
    for (email, back) in [
        ("b@example.test", "to a"),
        ("c@example.test", "to b"),
        ("d@example.test", "to c"),
    ] {
        accounts.moved(&ada, email, back, T0).await;
    }
    let to_b = accounts.revert("to b", T0 + 1).await.expect("used");
    let from_to = (&*to_b.before, to_b.restored.as_deref());
    assert_eq!(from_to, ("d@example.test", Some("b@example.test")));
    assert_eq!(accounts.revert("to c", T0 + 1).await, None, "after it");
    let to_a = accounts.revert("to a", T0 + 2).await.expect("before it");
    assert_eq!(to_a.restored.as_ref(), Some(&ada.email));
    assert_eq!(accounts.user(&ada).await.email, ada.email);

    // The first link used first ends all the others.
    let cy = accounts.account("cy").await;
    accounts
        .moved(&cy, "cy-b@example.test", "cy to a", T0)
        .await;
    accounts
        .moved(&cy, "cy-c@example.test", "cy to b", T0 + 1)
        .await;
    assert!(accounts.revert("cy to a", T0 + 2).await.is_some());
    assert_eq!(accounts.revert("cy to b", T0 + 2).await, None);
    assert_eq!(accounts.user(&cy).await.email, cy.email);
}

/// Nothing the account does ends a link: not a new password, a reset, a change asked and
/// taken back, another change, nor the asking to delete the account. Its time does, and
/// the erasing of the account.
#[tokio::test]
async fn only_its_time_and_the_erasing_of_the_account_end_a_link() {
    let (accounts, ada) = Accounts::start().await;
    let kept = accounts.session(&ada, "ada's session").await;
    accounts.moved(&ada, NEW, "back", T0).await;
    let changed = accounts.change_user_password(&ada.id, HASH, "changed", &kept.id, "ada's next");
    assert!(changed.await.expect("asked").is_some(), "a new password");
    accounts.mail_reset(&ada, NEW, T0 + 1).await;
    assert!(accounts.resets(HASH, T0 + 1).await);
    assert!(accounts.ask(&ada, "ada@third.example.test", T0 + 2).await);
    let cancelled = accounts.cancel_email_change(&ada.id).await;
    assert!(cancelled.expect("asked"), "taken back");
    let fourth = "ada@fourth.example.test";
    accounts.moved(&ada, fourth, "back again", T0 + 3).await;
    let asked = accounts.request_account_deletion(&ada.id, HASH, T0 + 4, T0 + 4 + 1_000);
    let asked = asked.await.expect("asked");
    assert!(matches!(asked, DeletionAsking::Asked(..)), "{asked:?}");

    let ended = T0 + EMAIL_REVERT_LIFETIME_MILLIS;
    let reverted = accounts.revert("back", ended - 1).await;
    let reverted = reverted.expect("while the account waits to be deleted");
    assert_eq!(reverted.restored, Some(ada.email));
    assert_eq!(accounts.revert("back again", ended).await, None);

    // Its time.
    let bo = accounts.account("bo").await;
    accounts
        .moved(&bo, "bo@new.example.test", "bo's back", T0)
        .await;
    assert_eq!(accounts.revert("bo's back", ended).await, None);
    accounts.remove_ended_signups(ended).await.expect("cleaned");
    assert_eq!(accounts.links().await, 0);

    // The erasing of the account.
    let cy = accounts.account("cy").await;
    accounts
        .moved(&cy, "cy@new.example.test", "cy's back", T0)
        .await;
    let begun = accounts.begin_account_erasure(&cy.id, T0 + 1, Erasing::AtOnce);
    assert!(matches!(begun.await, Ok(ErasureStart::Begun(_))));
    assert_eq!(accounts.links().await, 0);
    assert_eq!(accounts.revert("cy's back", T0 + 2).await, None);
}

/// While a link stands, its address is the account's to have back: no other account's
/// change, registration or new account takes it. The account itself may have it again.
#[tokio::test]
async fn while_a_link_stands_nobody_else_takes_its_address() {
    let (accounts, ada) = Accounts::start().await;
    let bob = accounts.account("bob").await;
    // A new account is made at the time it is: so is the link here.
    let t0 = now_millis();
    accounts.moved(&ada, NEW, "back", t0).await;
    let held = ada.email.to_uppercase();
    for (user, is_held) in [(&bob, true), (&ada, false)] {
        let asked = accounts.email_is_held(&held, &user.id, t0 + 1).await;
        assert_eq!(asked.expect("asked"), is_held, "of {}", user.username);
    }
    let asked = accounts.email_is_held_for_revert(&held, t0 + 1).await;
    assert!(asked.expect("asked"), "the link holds it");

    let is_moved = accounts.moves(&bob, &held, "bob's back", t0 + 1).await;
    assert!(!is_moved, "another account's change does not take it");
    let mut signup = Signup {
        id: new_id(),
        username: "cy".to_owned(),
        email: held.clone(),
        custom_name: String::new(),
        password_hash: HASH.to_owned(),
        language: String::new(),
        start: SignupStart::Alone,
        browser_hash: String::new(),
        created_at: t0 + 1,
        expires_at: t0 + 1 + SIGNUP_LIFETIME_MILLIS,
        terms_version: None,
        privacy_version: None,
        consented_at: None,
        age_confirmed: false,
    };
    let signed_up = accounts.create_signup(&mut signup, None, t0 + 1, None, None);
    let is_taken = matches!(signed_up.await, Err(StoreError::Conflict(Taken::Email)));
    assert!(is_taken, "a registration does not take it");
    let mut dee = User {
        id: new_id(),
        username: "dee".to_owned(),
        email: held,
        password_hash: HASH.to_owned(),
        ..User::default()
    };
    let created = accounts.create_user(&mut dee).await;
    let is_taken = matches!(created, Err(StoreError::Conflict(Taken::Email)));
    assert!(is_taken, "a new account does not take it");

    // The account's own change back to it is no other account's.
    accounts.moved(&ada, &ada.email, "back to b", t0 + 2).await;
    assert_eq!(accounts.user(&ada).await.email, ada.email);
    let ended = t0 + EMAIL_REVERT_LIFETIME_MILLIS + 2;
    let asked = accounts.email_is_held_for_revert(NEW, ended).await;
    assert!(!asked.expect("asked"), "a link that ended holds nothing");
}

/// An address somebody else has by then (as data from before, or a race the claim on
/// the names did not see) is not given back; instead the account's email address is
/// cleared so the address set after the change cannot recover it, and any pending
/// change, sessions, and reset links go too — even when other accounts already have an
/// empty address.
#[tokio::test]
async fn an_address_somebody_else_has_clears_the_accounts_email_and_the_rest_is_done() {
    let (accounts, ada) = Accounts::start().await;
    let bob = accounts.account("bob").await;
    let empty = accounts.account("empty").await;
    without_address(&accounts, &empty).await;
    accounts.session(&ada, "ada's session").await;
    accounts.moved(&ada, NEW, "back", T0).await;
    assert!(accounts.ask(&ada, "ada@third.example.test", T0 + 1).await);
    accounts.mail_reset(&ada, NEW, T0 + 1).await;
    let (email, id) = (&ada.email, &bob.id);
    let planted = format!("UPDATE users SET email = '{email}' WHERE id = '{id}'");
    assert_eq!(run(&accounts, planted).await, 1);

    let reverted = accounts.revert("back", T0 + 2).await.expect("used");
    assert_eq!(reverted.restored, None);
    let now = accounts.user(&ada).await;
    assert_eq!(now.email, "", "the account's email address is cleared");
    let found = accounts.account_by_email(NEW).await.is_ok();
    assert!(!found, "the previous address no longer finds the account");
    let waiting = accounts.email_change_of(&ada.id, T0 + 3).await;
    assert_eq!(waiting.expect("read"), None, "nor does a change wait");
    assert!(!accounts.resets("a hash", T0 + 3).await, "reset links end");
    assert!(now.password_is_locked());
    assert!(!accounts.has_session("ada's session", T0 + 3).await);
}

/// Reverting removes SSO identities linked strictly after the revert link's `created_at`
/// (`created_at > link.created_at`) and keeps those linked at or before it
/// (`created_at <= link.created_at`).
#[tokio::test]
async fn identities_linked_after_the_revert_link_are_removed_and_earlier_ones_stay() {
    let (accounts, ada) = Accounts::start().await;
    let bob = accounts.account("bob").await;
    accounts.tie(&ada, "before", &ada.email, T0 - 1).await;
    accounts.tie(&ada, "at-boundary", &ada.email, T0).await;
    accounts.moved(&ada, NEW, "back", T0).await;
    accounts.tie(&ada, "after", NEW, T0 + 1).await;
    accounts.tie(&bob, "bobs", &bob.email, T0 + 1).await;
    let reverted = accounts.revert("back", T0 + 2).await.expect("used");
    assert_eq!(reverted.unlinked_identities, 1, "the later one");
    assert_eq!(accounts.subjects(&ada).await, ["before", "at-boundary"]);
    assert_eq!(accounts.subjects(&bob).await, ["bobs"], "untouched");
}

fn oidc_provider(issuer: &str) -> StoredProvider {
    StoredProvider {
        id: String::new(),
        org_id: String::new(),
        issuer: issuer.to_owned(),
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

/// Identities linked through `finish_oidc_link` after an email change in the very same
/// millisecond — even after rapid changes that bumped `email_reverts.created_at` — still
/// receive `created_at > link.created_at` and are removed when the link is used.
#[tokio::test]
async fn a_same_millisecond_oidc_link_after_a_change_is_removed_on_revert() {
    let (accounts, _) = Accounts::start().await;
    let cy = accounts.account("cy").await;
    let session = accounts.session(&cy, "cy's session").await;
    let session = (&session, "cy's session");
    accounts.link(session, "cy-owner", &cy.email, T0).await;
    let last = "cy-c@example.test";
    accounts
        .moved(&cy, "cy-b@example.test", "cy-to-a", T0)
        .await;
    accounts.moved(&cy, last, "cy-to-b", T0).await;
    accounts.link(session, "cy-attacker", last, T0).await;
    // Reverting `cy-to-b` (which bumped to T0 + 1) still removes `cy-attacker`.
    let reverted = accounts.revert("cy-to-b", T0 + 5).await.expect("used");
    assert_eq!(reverted.unlinked_identities, 1, "attacker identity removed");
    assert_eq!(accounts.subjects(&cy).await, ["cy-owner"]);
}

/// Even when an email change carries an earlier timestamp than an identity already tied
/// to the account (lock contention or clock step-back), `email_revert::insert` clamps
/// the revert link's `created_at` to at least that identity's `created_at` so pre-existing
/// identities stay and any identity linked afterward is still bumped past it and removed.
#[tokio::test]
async fn an_identity_linked_before_a_stale_change_timestamp_stays_and_a_later_one_goes() {
    let (accounts, ada) = Accounts::start().await;
    let session = accounts.session(&ada, "ada's session").await;
    let session = (&session, "ada's session");
    // Pre-existing identity stamped ahead of the change's `now` (`T0 + 5` > `T0`).
    accounts.tie(&ada, "owner-ahead", &ada.email, T0 + 5).await;
    accounts.moved(&ada, NEW, "back", T0).await;
    accounts.link(session, "attacker-after", NEW, T0).await;
    let reverted = accounts.revert("back", T0 + 10).await.expect("used");
    assert_eq!(reverted.unlinked_identities, 1, "only later identity goes");
    assert_eq!(accounts.subjects(&ada).await, ["owner-ahead"]);
}

/// An identity tied via `finish_oidc_carry_over` (`tie_unless_taken`) at the same
/// millisecond as an email change is bumped past the revert link and removed on revert,
/// while the former identity tied earlier stays.
#[tokio::test]
async fn a_same_millisecond_carried_over_identity_after_a_change_is_removed_on_revert() {
    let (accounts, ada) = Accounts::start().await;
    let actor = new_id();
    let put = async |issuer: &str, read: Option<&StoredProvider>, grace: Duration| {
        let provider = oidc_provider(issuer);
        let put = accounts.put_oidc_provider_as_read(&provider, read, &actor, grace);
        let put = put.await.expect("asked").expect("stored");
        let ProviderPut { provider, .. } = put;
        provider
    };
    let old = put(ISSUER, None, Duration::ZERO).await;
    let new_issuer = "https://new-idp.example.test";
    let new = put(new_issuer, Some(&old), Duration::from_hours(24)).await;
    let now = now_millis();
    accounts.tie(&ada, "ada-old", &ada.email, now - 10).await;
    accounts.moved(&ada, NEW, "back", now).await;

    let held = HeldSignIn {
        held_hash: "held-carry-digest".to_owned(),
        org_id: new.org_id.clone(),
        provider_id: new.id.clone(),
        revision: new.revision,
        issuer: new_issuer.to_owned(),
        subject: "ada-carried".to_owned(),
        email: NEW.to_owned(),
        email_unverified: false,
        name: "Ada".to_owned(),
        preferred_username: "ada".to_owned(),
        created_at: now,
        expires_at: now + 60_000,
    };
    let is_held = accounts.hold_oidc_sign_in(&held).await.expect("asked");
    assert!(is_held, "sign-in held");
    let mut session = Session {
        id: new_id(),
        created_at: now,
        expires_at: now + 60_000,
        ..Session::default()
    };
    let carry = CarryOver {
        provider_id: &new.id,
        held_hash: &held.held_hash,
        former: identity("ada-old"),
        now,
    };
    let carried = accounts.finish_oidc_carry_over(carry, &mut session, "carried-session");
    let is_carried = carried.await.expect("asked").is_ok();
    assert!(is_carried, "carried over at the same millisecond");

    let reverted = accounts.revert("back", now + 1).await.expect("used");
    assert_eq!(reverted.unlinked_identities, 1, "the carried-over one");
    assert_eq!(accounts.subjects(&ada).await, ["ada-old"]);
}

/// A locked password proves nothing to the store either, for the requests that checked
/// it before it was locked: no session, new password, change of address, asking to be
/// deleted or removed identity comes of them. A reset link, or the operator, sets a
/// new one, which is taken.
#[tokio::test]
async fn a_locked_password_proves_nothing_until_a_new_one_is_set() {
    let (accounts, ada) = Accounts::start().await;
    accounts.moved(&ada, NEW, "back", T0).await;
    let late = accounts.session(&ada, "checked before").await;
    accounts.revert("back", T0 + 1).await.expect("used");

    let another = Session {
        id: new_id(),
        ..late.clone()
    };
    assert!(!accounts.signs_in(&another, "a login", HASH).await);
    assert!(!accounts.confirms(&ada, &late, "confirmed", T0 + 2).await);
    let changed = accounts.change_user_password(&ada.id, HASH, "theirs", &late.id, "theirs");
    assert!(changed.await.expect("asked").is_none(), "no new password");
    assert!(!accounts.ask(&ada, "theirs@example.test", T0 + 2).await);
    let asked = accounts.request_account_deletion(&ada.id, HASH, T0 + 2, T0 + 3);
    assert_eq!(asked.await.expect("asked"), DeletionAsking::Changed);
    let unlinked = accounts.unlink_identity(&ada.id, HASH, identity("ada"));
    assert_eq!(unlinked.await.expect("asked"), Unlinked::AccountChanged);

    // A reset link sets a new password, which is taken.
    accounts.mail_reset(&ada, &ada.email, T0 + 3).await;
    assert!(accounts.resets("new hash", T0 + 3).await);
    assert!(!accounts.user(&ada).await.password_is_locked());
    assert!(accounts.signs_in(&another, "a login", "new hash").await);
    // So does the operator.
    let bo = accounts.account("bo").await;
    accounts
        .moved(&bo, "bo@new.example.test", "bo's back", T0)
        .await;
    accounts.revert("bo's back", T0 + 1).await.expect("used");
    assert!(accounts.user(&bo).await.password_is_locked());
    let reset = accounts.reset_user_password(&bo.username, "the operator's");
    let _ = reset.await.expect("set");
    assert!(!accounts.user(&bo).await.password_is_locked());
}

/// Of two uses of one link at once, one gives the address back.
#[tokio::test]
async fn of_two_uses_at_once_one_is_taken() {
    let (accounts, ada) = Accounts::start().await;
    accounts.moved(&ada, NEW, "back", T0).await;
    let (one, two) = tokio::join!(
        accounts.revert("back", T0 + 1),
        accounts.revert("back", T0 + 1)
    );
    assert!(one.is_some() != two.is_some(), "{one:?} {two:?}");
}

/// Passkeys registered before an email change stay on revert, while passkeys registered
/// after the change (even in the same millisecond) are deleted and reported in
/// `removed_passkeys`.
#[tokio::test]
async fn passkeys_made_after_the_change_are_removed_on_revert_and_earlier_ones_stay() {
    let (accounts, ada) = Accounts::start().await;
    let session = accounts.session(&ada, "a digest").await;
    assert!(accounts.confirms(&ada, &session, "its next", T0).await);
    let of = (&*ada.id, &*session.id);
    let keys = async || {
        let keys = accounts.passkeys_of_user(&ada.id).await.expect("listed");
        keys.into_iter().map(|key| key.id).collect::<Vec<_>>()
    };
    let before = accounts.added_key(of, "Owner Key").await;
    accounts.moved(&ada, NEW, "back", T0).await;
    accounts.step_up(of, &before, "stepped up").await;
    let after = accounts.added_key(of, "Intruder Key").await;
    let mut both = [before.clone(), after];
    both.sort();
    let mut listed = keys().await;
    listed.sort();
    assert_eq!(listed, both);
    let reverted = accounts.revert("back", T0 + 1).await.expect("used");
    assert_eq!(
        reverted.removed_passkeys, 1,
        "only post-change passkey goes"
    );
    assert_eq!(keys().await, [before], "pre-existing passkey stays");
}

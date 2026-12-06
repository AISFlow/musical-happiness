//! The outbox of outgoing mail as the writes of its causes see it: a message is queued
//! with its cause or not at all, a password set withdraws the reset mail that waits,
//! and an erased account takes the messages to its address with it.

use fvoci_model::{MailKind, OrgRole, User, new_id};
use fvoci_store::{Erasing, ErasureEnd, ErasureStart, MailPayload, NewMail};

use crate::common;
use crate::lock_gate::Gate;
use crate::mail_outbox::{NOW, claim_of, outbox, queue};
use crate::signups::signup;

/// A message that cannot be queued takes its cause with it: the registration it was to
/// confirm is not made.
#[tokio::test]
async fn a_message_not_queued_takes_its_cause_with_it() {
    let test = common::setup().await;
    let mut pending = signup("pia", "pia@example.test", NOW);
    let payload = MailPayload::new("{}".to_owned());
    let mail = NewMail {
        id: &new_id(),
        kind: MailKind::EmailVerification,
        recipient: "not an address",
        user_id: None,
        org_id: None,
        payload: &payload,
        now: NOW,
    };
    test.create_signup(&mut pending, None, NOW, None, Some(mail))
        .await
        .expect_err("the message is refused");
    assert_eq!(
        test.live_signup(fvoci_store::SignupLookup::Email("pia@example.test"), NOW)
            .await
            .expect("read"),
        None,
        "the registration went with its message"
    );
    assert_eq!(outbox(&test).await, Vec::<String>::new());
    let id = new_id();
    let mail = NewMail {
        id: &id,
        recipient: "pia@example.test",
        ..mail
    };
    test.create_signup(&mut pending, None, NOW, None, Some(mail))
        .await
        .expect("made with its message");
    assert_eq!(outbox(&test).await, ["pia@example.test waits 0"]);
    test.teardown().await;
}

/// The link of a change of address is queued with the change, or neither is.
#[tokio::test]
async fn a_change_of_address_is_asked_with_its_link_or_not_at_all() {
    let test = common::setup().await;
    let mut ada = User {
        id: new_id(),
        username: "ada".to_owned(),
        email: "ada@example.test".to_owned(),
        password_hash: "hash".to_owned(),
        ..User::default()
    };
    test.create_user(&mut ada).await.expect("an account");
    let payload = MailPayload::new("{}".to_owned());
    let mail = NewMail {
        id: &new_id(),
        kind: MailKind::EmailChange,
        recipient: "not an address",
        user_id: Some(&ada.id),
        org_id: None,
        payload: &payload,
        now: NOW,
    };
    test.ask_email_change(&ada.id, "hash", "new@example.test", NOW, Some(&mail))
        .await
        .expect_err("the message is refused");
    assert_eq!(
        test.email_change_of(&ada.id, NOW).await.expect("read"),
        None,
        "the change went with its message"
    );
    assert_eq!(outbox(&test).await, Vec::<String>::new());
    let id = new_id();
    let mail = NewMail {
        id: &id,
        recipient: "new@example.test",
        ..mail
    };
    assert!(
        test.ask_email_change(&ada.id, "hash", "new@example.test", NOW, Some(&mail))
            .await
            .expect("asked with its message")
    );
    assert_eq!(outbox(&test).await, ["new@example.test waits 0"]);
    test.teardown().await;
}
/// A reset's link is made for its message only while the message waits: the password
/// set withdraws it, in the same transaction, and no link is made for it after.
#[tokio::test]
async fn a_reset_link_is_made_for_its_message_only_while_it_waits() {
    let test = common::setup().await;
    let mut ada = User {
        id: new_id(),
        username: "ada".to_owned(),
        email: "ada@example.test".to_owned(),
        password_hash: "hash".to_owned(),
        ..User::default()
    };
    test.create_user(&mut ada).await.expect("an account");
    let payload = MailPayload::new("{}".to_owned());
    let id = new_id();
    test.queue_mail(&[NewMail {
        id: &id,
        kind: MailKind::PasswordReset,
        recipient: &ada.email,
        user_id: Some(&ada.id),
        org_id: None,
        payload: &payload,
        now: NOW,
    }])
    .await
    .expect("queued");
    assert!(
        test.create_mailed_password_reset(&ada.id, &ada.email, "first", NOW, &id)
            .await
            .expect("ran")
    );
    let _ = test
        .consume_password_reset("first", "another hash", NOW + 1)
        .await
        .expect("ran")
        .expect("the password is set");
    assert_eq!(outbox(&test).await, ["ada@example.test withdrawn 0"]);
    assert!(
        !test
            .create_mailed_password_reset(&ada.id, &ada.email, "second", NOW + 2, &id)
            .await
            .expect("ran"),
        "its message was withdrawn"
    );
    let links = test
        .texts_unchecked("SELECT count(*)::text FROM password_resets")
        .await
        .expect("read");
    assert_eq!(links, ["0"], "no link was made for it");
    test.teardown().await;
}
/// An account erased takes with it every message to its address, sent or waiting, in
/// any letter case: an invitation names no account, and is gone as well. Another's
/// message stays.
#[tokio::test]
async fn an_erased_account_takes_the_messages_to_its_address_with_it() {
    let test = common::setup().await;
    // The first account is the server's admin, and the organization's: not the one erased.
    let keeper = common::user(&test, "keeper").await;
    test.execute_unchecked(&format!(
        "UPDATE organization_members SET role = '{}' WHERE user_id = '{keeper}' \
         AND org_id = '{}'",
        OrgRole::Admin.as_str(),
        test.org_id,
    ))
    .await
    .expect("the keeper administers the organization");
    let mut ada = User {
        id: new_id(),
        username: "ada".to_owned(),
        email: "Ada@example.test".to_owned(),
        password_hash: "hash".to_owned(),
        ..User::default()
    };
    test.create_user(&mut ada).await.expect("an account");
    let org = test.org_id.clone();
    queue(
        &test,
        MailKind::Invitation,
        "ada@example.test",
        Some(&org),
        NOW,
    )
    .await;
    let sent = queue(
        &test,
        MailKind::Invitation,
        "ADA@example.test",
        Some(&org),
        NOW + 1,
    )
    .await;
    test.execute_unchecked(&format!(
        "UPDATE mail_outbox SET outcome = 'sent', outcome_at = created_at WHERE id = '{sent}'"
    ))
    .await
    .expect("sent");
    queue(
        &test,
        MailKind::Invitation,
        "bob@example.test",
        Some(&org),
        NOW + 2,
    )
    .await;
    let start = test
        .begin_account_erasure(&ada.id, NOW, Erasing::AtOnce)
        .await
        .expect("the erasure begins");
    assert!(matches!(start, ErasureStart::Begun(_)), "{start:?}");
    for org_id in test
        .organizations_of_account(&ada.id)
        .await
        .expect("the account's organizations")
    {
        test.for_org(&org_id)
            .expect("an organization")
            .erase_account_from_organization(&ada.id, Erasing::AtOnce)
            .await
            .expect("erased from it");
    }
    assert_eq!(
        test.finish_account_erasure(&ada.id, NOW + 3)
            .await
            .expect("the erasure ends"),
        ErasureEnd::Erased
    );
    assert_eq!(outbox(&test).await, ["bob@example.test waits 0"]);
    test.teardown().await;
}

/// A link stands against the attempts of older messages: an older message's attempt
/// makes its link while no newer one has made one (each asking is mailed), and none
/// once a newer one has, though it waited for that renewal's commit. The newer one's
/// own retry renews its link.
#[tokio::test]
async fn an_older_message_makes_no_link_over_a_newer_ones() {
    let test = common::setup().await;
    let mut pending = signup("pia", "pia@example.test", NOW);
    test.create_signup(&mut pending, None, NOW, None, None)
        .await
        .expect("a registration");
    let confirmation = async |at| {
        let id = queue(
            &test,
            MailKind::EmailVerification,
            "pia@example.test",
            None,
            at,
        )
        .await;
        claim_of(&test, &id, at).await.expect("claimed")
    };
    let older = confirmation(NOW).await;
    let newer = confirmation(NOW + 1).await;
    assert_eq!(
        test.renew_signup_link_for(&older, &pending.id, "older", NOW)
            .await
            .expect("renewed")
            .as_deref(),
        Some("pia"),
        "the newer message has made no link"
    );
    // The newer message's renewal, not yet committed as the older one's comes again.
    let mut gate = Gate::holding(
        &test,
        &format!(
            "UPDATE signups SET token_hash = 'newer', token_expires_at = expires_at, \
             token_mail_id = m.id, token_mail_queued_at = m.created_at \
             FROM mail_outbox AS m WHERE signups.id = '{}' AND m.id = '{}'",
            pending.id, newer.id
        ),
    )
    .await;
    let store = gate.second_store(&test).await;
    let signup_id = pending.id.clone();
    let again = tokio::spawn(async move {
        store
            .renew_signup_link_for(&older, &signup_id, "older again", NOW)
            .await
    });
    gate.stopped(&again).await;
    gate.commit().await;
    let renewed = again.await.expect("the renewal ends").expect("read");
    assert_eq!(renewed, None, "the newer message's link stands");
    assert!(
        test.signup_link_stands(&pending.id, "newer", NOW)
            .await
            .expect("read")
    );
    assert_eq!(
        test.renew_signup_link_for(&newer, &pending.id, "newer again", NOW)
            .await
            .expect("renewed")
            .as_deref(),
        Some("pia"),
        "a message renews its own link"
    );
    test.teardown().await;
}

/// Cancelling or replacing an email-change request withdraws the user's prior open
/// `email_change` outbox rows so a stale deferred message cannot mint a link for a
/// later request.
#[tokio::test]
async fn cancelling_or_replacing_an_email_change_withdraws_prior_open_mail() {
    let test = common::setup().await;
    let mut ada = User {
        id: new_id(),
        username: "ada".to_owned(),
        email: "ada@example.test".to_owned(),
        password_hash: "hash".to_owned(),
        ..User::default()
    };
    test.create_user(&mut ada).await.expect("an account");
    let payload = MailPayload::new("{}".to_owned());
    let first_id = new_id();
    let first = NewMail {
        id: &first_id,
        kind: MailKind::EmailChange,
        recipient: "one@example.test",
        user_id: Some(&ada.id),
        org_id: None,
        payload: &payload,
        now: NOW,
    };
    assert!(
        test.ask_email_change(&ada.id, "hash", "one@example.test", NOW, Some(&first))
            .await
            .expect("first ask")
    );
    assert!(test.cancel_email_change(&ada.id).await.expect("cancelled"));
    assert_eq!(outbox(&test).await, ["one@example.test withdrawn 0"]);

    let second_id = new_id();
    let second = NewMail {
        id: &second_id,
        recipient: "two@example.test",
        now: NOW + 1,
        ..first
    };
    assert!(
        test.ask_email_change(&ada.id, "hash", "two@example.test", NOW + 1, Some(&second))
            .await
            .expect("second ask")
    );
    // Replacing the request (even without queuing a new mail, e.g. under quota) withdraws
    // the previous open `email_change` message in the same transaction.
    assert!(
        test.ask_email_change(&ada.id, "hash", "two@example.test", NOW + 2, None)
            .await
            .expect("third ask")
    );
    assert_eq!(
        outbox(&test).await,
        [
            "one@example.test withdrawn 0",
            "two@example.test withdrawn 0",
        ]
    );
    test.teardown().await;
}

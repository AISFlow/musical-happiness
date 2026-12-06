//! The mailer's own parts: its hourly limits, the secrets it seals for the outbox, the
//! backoff of the drain and the suppression list. What the drain does with the outbox
//! is the API tests' (`tests/api/mail_outbox.rs`).

use std::time::Duration;

use super::*;

/// A mailer of `settings` that sends nothing, counting into `metrics`.
fn mailer_with(settings: &SmtpSettings, metrics: Metrics) -> Mailer {
    Mailer::with_outbound(settings, None, metrics, SecretKey::random()).expect("a mailer")
}

#[test]
fn a_root_on_this_machine_only_is_told_apart() {
    for root in [
        "http://localhost:8000",
        "http://127.0.0.1/boards",
        "http://127.0.0.2",
        "https://[::1]:8443",
        "http://LOCALHOST",
        "http://boards.localhost",
        "http://0.0.0.0:8000",
        "http://[::]:8000",
        "http://[::ffff:127.0.0.1]:8000",
        "http://127.1",
        "http://localhost.:8000",
        "HTTP://LocalHost",
    ] {
        assert!(is_loopback_root(root), "{root}");
    }
    for root in [
        "https://boards.example.test",
        "http://10.0.0.5:8000",
        "https://[2001:db8::1]",
        "http://127.0.0.1.example.test",
        "not a url",
    ] {
        assert!(!is_loopback_root(root), "{root}");
    }
}

#[test]
fn invitation_address_quota_admits_up_to_hourly_limit_case_insensitively() {
    let settings = SmtpSettings {
        invitation_mail_per_address_hour: 2,
        ..SmtpSettings::default()
    };
    let mailer = mailer_with(&settings, Metrics::none());
    let first_recipients = [
        "Target@Example.test".to_owned(),
        "other@example.test".to_owned(),
    ];
    let first = mailer.admit_invitation_addresses(&first_recipients);
    assert_eq!(
        first.iter().map(Option::is_some).collect::<Vec<_>>(),
        [true, true]
    );
    let second = mailer.admit_invitation_addresses(&[
        "target@example.test".to_owned(),
        "other@example.test".to_owned(),
    ]);
    assert_eq!(
        second.iter().map(Option::is_some).collect::<Vec<_>>(),
        [true, true],
        "second message in the hour fits"
    );
    let third = mailer.admit_invitation_addresses(&[
        "TARGET@EXAMPLE.TEST".to_owned(),
        "fresh@example.test".to_owned(),
    ]);
    assert_eq!(
        third.iter().map(Option::is_some).collect::<Vec<_>>(),
        [false, true],
        "third to target in the same hour is silently skipped while fresh address passes"
    );
    // Refunding `first` frees one slot for target and other without disturbing `third`.
    mailer.give_back_invitation_addresses(&first_recipients, &first);
    let after_refund = mailer.admit_invitation_addresses(&["target@example.test".to_owned()]);
    assert!(
        after_refund[0].is_some(),
        "refunded slot is available again"
    );
}

#[test]
fn a_workspace_is_told_of_its_hour_before_its_organization_of_its_own() {
    let settings = SmtpSettings {
        invitation_mail_per_hour: 4,
        ..SmtpSettings::default()
    };
    let mailer = mailer_with(&settings, Metrics::none());
    let first = mailer
        .count_invitations("w1", "org", 6, 3)
        .expect("three of the workspace's four");
    assert!(matches!(
        mailer.count_invitations("w1", "org", 6, 2),
        Err(InvitationRefusal::WorkspaceHourlyLimit(_))
    ));
    mailer
        .count_invitations("w2", "org", 6, 3)
        .expect("the organization's six, in another workspace");
    assert!(matches!(
        mailer.count_invitations("w3", "org", 6, 1),
        Err(InvitationRefusal::OrgHourlyLimit(_))
    ));
    mailer
        .count_invitations("w3", "other", 6, 1)
        .expect("another organization has its own hour");
    mailer.give_back_invitations("w1", "org", first);
    mailer
        .count_invitations("w1", "org", 6, 3)
        .expect("refunded workspace and org invitation quota is available again");
}

#[test]
fn every_recovery_hour_is_its_own_and_counts_any_letter_case() {
    let settings = SmtpSettings {
        mail_reset_per_account_hour: 2,
        ..SmtpSettings::default()
    };
    let mailer = mailer_with(&settings, Metrics::none());
    assert!(mailer.count_reset("Pia@Example.test"));
    assert!(mailer.count_reset("pia@example.test"));
    assert!(!mailer.count_reset("PIA@EXAMPLE.TEST"));
    let first_verification = mailer
        .count_verification("pia@example.test")
        .expect("an hour of its own");
    assert!(mailer.count_verification("PIA@EXAMPLE.TEST").is_some());
    assert!(mailer.count_verification("pia@example.test").is_none());
    mailer.give_back_verification("Pia@Example.test", first_verification);
    assert!(
        mailer.count_verification("pia@example.test").is_some(),
        "giving back frees the verification slot case-insensitively"
    );
    assert!(
        mailer.count_verification_resend("pia@example.test"),
        "verification resends have their own hourly bucket"
    );
    assert!(mailer.count_verification_resend("PIA@EXAMPLE.TEST"));
    assert!(!mailer.count_verification_resend("pia@example.test"));
    let first_change = mailer
        .count_email_change("account")
        .expect("first email change");
    assert!(mailer.count_email_change("account").is_some());
    assert!(mailer.count_email_change("account").is_none());
    mailer.give_back_email_change("account", first_change);
    assert!(
        mailer.count_email_change("account").is_some(),
        "refunding email-change reservation frees its slot"
    );
    assert!(
        mailer.count_due_reminder("account").is_none(),
        "a server that sends no mail counts no reminder"
    );
}

#[test]
fn a_secret_opens_for_its_message_only_and_with_this_key_only() {
    let smtp = SmtpSettings {
        smtp_host: "smtp.example.test".to_owned(),
        mail_from: "sender@example.test".to_owned(),
        ..SmtpSettings::default()
    };
    let mail = MailSettings::default();
    let err = Mailer::new(&smtp, &mail, "https://example.test", Metrics::none(), None)
        .expect_err("enabled mail without FVOCI_SECRET_KEY must fail");
    assert!(
        err.to_string().contains(crate::config::SECRET_KEY_ENV),
        "{err}"
    );

    let key = SecretKey::from_base64(&format!("{}=", "A".repeat(43))).expect("a key");
    let first = Mailer::new(
        &smtp,
        &mail,
        "https://example.test",
        Metrics::none(),
        Some(&key),
    )
    .expect("first mailer");
    let sealed = first.seal("the token", "message-1");
    assert!(!sealed.contains("the token"));
    assert_eq!(first.open(&sealed, "message-1"), Ok("the token".to_owned()));
    assert_eq!(first.open(&sealed, "message-2"), Err(Unreadable));

    let restarted = Mailer::new(
        &smtp,
        &mail,
        "https://example.test",
        Metrics::none(),
        Some(&key),
    )
    .expect("restarted mailer");
    assert_eq!(
        restarted.open(&sealed, "message-1"),
        Ok("the token".to_owned()),
        "a restarted Mailer with the same FVOCI_SECRET_KEY opens sealed payloads"
    );

    let rotated_key = {
        use base64::Engine as _;
        SecretKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([2_u8; 32]))
            .expect("other key")
    };
    let rotated = Mailer::new(
        &smtp,
        &mail,
        "https://example.test",
        Metrics::none(),
        Some(&rotated_key),
    )
    .expect("rotated mailer");
    assert_eq!(
        rotated.open(&sealed, "message-1"),
        Err(Unreadable),
        "a different FVOCI_SECRET_KEY does not open earlier payloads"
    );
}

#[test]
fn the_backoff_grows_fourfold_from_a_second_to_an_hour_and_waits_as_asked() {
    for (attempts, full) in [
        (1, 1),
        (2, 4),
        (3, 16),
        (4, 64),
        (6, 1024),
        (7, 3600),
        (20, 3600),
    ] {
        let full = Duration::from_secs(full);
        for _ in 0..20 {
            let wait = Drain::backoff(attempts, None);
            assert!(
                wait >= full / 2 && wait <= full,
                "attempt {attempts}: {wait:?} of {full:?}"
            );
        }
    }
    assert_eq!(
        Drain::backoff(1, Some(Duration::from_secs(90))),
        Duration::from_secs(90),
        "never sooner than the way asked"
    );
}

/// A suppression list of every address at `suppressed.test`, there for good.
struct Suppressing;

impl suppression::SuppressionList for Suppressing {
    fn reason_of<'a>(&'a self, address: &'a str) -> suppression::Lookup<'a> {
        let reason = address
            .ends_with("@suppressed.test")
            .then_some(fvoci_model::MailSuppressionReason::HardBounce);
        Box::pin(async move { Ok(reason) })
    }
}

/// A suppression list that cannot say: its store fails, or never answers.
enum CannotSay {
    Failing,
    Hanging,
}

impl suppression::SuppressionList for CannotSay {
    fn reason_of<'a>(&'a self, _address: &'a str) -> suppression::Lookup<'a> {
        match self {
            Self::Failing => Box::pin(async { Err(fvoci_store::StoreError::NoRows) }),
            Self::Hanging => Box::pin(std::future::pending()),
        }
    }
}

/// The count of the counter `name` of the label `label`.
fn counted_as(metrics: &Metrics, name: &str, label: &str) -> u64 {
    let text = String::from_utf8(metrics.render().expect("kept").expect("rendered")).expect("text");
    let prefix = format!("{name}{{{label}}} ");
    text.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|value| value.parse().ok())
        .expect("a counter of the label")
}

/// A message to `to`.
fn message_to(to: &str) -> Outgoing {
    let server: crate::config::ServerUrl = "https://example.test".parse().expect("a URL");
    let link = SecretLink::new(&server, SecretPage::ResetPassword, "secret");
    let content = Content::reset(&link, crate::app::language::Language::English);
    Outgoing {
        from: "sender@example.test".parse().expect("an address"),
        to: to.parse().expect("an address"),
        subject: content.subject,
        plain: content.plain,
        html: content.html,
        language: content.language,
    }
}

#[tokio::test]
async fn a_suppressed_recipient_is_counted_by_why() {
    let metrics = Metrics::kept().expect("metrics");
    let mut mailer = mailer_with(&SmtpSettings::default(), metrics.clone());
    mailer.suppression = Some(Arc::new(Suppressing));
    assert!(mailer.is_suppressed(&message_to("A@suppressed.test")).await);
    assert!(!mailer.is_suppressed(&message_to("b@example.test")).await);
    let reason = |reason: &str| {
        counted_as(
            &metrics,
            "fvoci_mail_suppressed_total",
            &format!("reason=\"{reason}\""),
        )
    };
    assert_eq!(reason("hard_bounce"), 1);
    assert_eq!(reason("complaint"), 0);
}

/// A list that fails, or does not answer within its time, lets the message go, and the
/// cause is counted.
#[tokio::test(start_paused = true)]
async fn a_list_that_cannot_say_lets_the_message_go_and_is_counted() {
    for (list, cause) in [
        (CannotSay::Failing, "error"),
        (CannotSay::Hanging, "timeout"),
    ] {
        let metrics = Metrics::kept().expect("metrics");
        let mut mailer = mailer_with(&SmtpSettings::default(), metrics.clone());
        mailer.suppression = Some(Arc::new(list));
        let started = tokio::time::Instant::now();
        assert!(
            !mailer.is_suppressed(&message_to("a@example.test")).await,
            "{cause}"
        );
        let unread = counted_as(
            &metrics,
            "fvoci_mail_suppression_unread_total",
            &format!("cause=\"{cause}\""),
        );
        assert_eq!(unread, 1, "{cause}");
        assert!(
            started.elapsed() <= suppression::LOOKUP_TIMEOUT + Duration::from_secs(1),
            "{cause}: waited {:?}",
            started.elapsed()
        );
    }
}

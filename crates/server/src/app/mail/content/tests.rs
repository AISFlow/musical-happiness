use fvoci_model::{
    CollectionSource, ContainerKind, DueReminderKind, MailKind, PeriodYm, WorkspaceRole,
};

use super::*;
use crate::app::mail::intake::Booked;
use crate::app::mail::{AnnualNotice, PrivacyContact, Provision, SecretLink, SecretPage};

/// The link to `page` of a server at `https://example.test` with `secret`.
fn secret_link(page: SecretPage, secret: &str) -> SecretLink {
    let server: crate::config::ServerUrl = "https://example.test".parse().expect("a URL");
    SecretLink::new(&server, page, secret)
}

/// Renders one representative sample of `kind` in `language`, plus its expected CTA URL if any.
fn sample_for(kind: MailKind, language: Language) -> (Content, Option<String>) {
    let contact = PrivacyContact {
        policy: Some("https://example.test/privacy"),
        server: "https://example.test",
    };
    match kind {
        MailKind::PasswordReset => {
            let link = secret_link(SecretPage::ResetPassword, "reset-token");
            (Content::reset(&link, language), Some(link.into_string()))
        }
        MailKind::EmailVerification => {
            let link = secret_link(SecretPage::VerifyEmail, "verify-token");
            (
                Content::verification(&link, "ada", language),
                Some(link.into_string()),
            )
        }
        MailKind::EmailChange => {
            let link = secret_link(SecretPage::ConfirmEmail, "change-token");
            (
                Content::email_change(&link, "ada", language),
                Some(link.into_string()),
            )
        }
        MailKind::EmailChanged => {
            let link = secret_link(SecretPage::RevertEmail, "revert-token");
            (
                Content::email_changed(&link, "ada", language),
                Some(link.into_string()),
            )
        }
        MailKind::EmailReverted => (Content::email_reverted("ada", language), None),
        MailKind::PasskeyAdded => (Content::passkey_added("ada", "YubiKey 5C", language), None),
        MailKind::EduVerification => {
            let link = secret_link(SecretPage::ConfirmEdu, "edu-token");
            (
                Content::edu_verification(&link, "FVOCI Lab", language),
                Some(link.into_string()),
            )
        }
        MailKind::Invitation => {
            let url = "https://example.test/invite/inv-token";
            let invited = Invited {
                inviter: "Ada",
                organization: "Acme",
                place: Some(Place {
                    kind: ContainerKind::Board,
                    title: "Roadmap",
                }),
            };
            let content = Content::invitation(url, language, WorkspaceRole::Guest, &invited)
                .with_invitation_notice("Acme", WorkspaceRole::Guest, 7, &contact);
            (content, Some(url.to_owned()))
        }
        MailKind::DueReminder => {
            let url = "https://example.test/w/ws-1/boards/b-1/-/c-1";
            let content = Content::due_reminder(
                url,
                language,
                &DueReminderMail {
                    card_title: "Launch checklist",
                    board_title: "Release",
                    due_date: "2026-08-15",
                    kind: DueReminderKind::DayBefore,
                },
            );
            (content, Some(url.to_owned()))
        }
        MailKind::BookingConfirmation => {
            let booked = Booked {
                title: "Office hours",
                local: "2026-03-05 14:00 – 14:20 (Asia/Seoul)".to_owned(),
                utc: "2026-03-05 05:00".to_owned(),
            };
            (Content::booking_confirmation(language, &booked), None)
        }
        MailKind::FormQuota => {
            let url = "https://example.test/org/org-1";
            let period = PeriodYm::of_millis(1_772_668_800_000).expect("valid period");
            (
                Content::form_quota(url, language, period, "Acme"),
                Some(url.to_owned()),
            )
        }
        MailKind::PrivacyNotice => {
            let sources = [CollectionSource::direct(1_700_000_000_000)];
            let content = Content::annual_privacy_notice(
                &AnnualNotice {
                    year: 2026,
                    sources: &sources,
                    settings: "https://example.test/?settings=privacy",
                    contact,
                    provision: &Provision::None,
                },
                Some(language),
            )
            .expect("annual privacy notice");
            (content, None)
        }
    }
}

#[test]
fn the_first_language_the_mail_is_written_in_is_taken_or_else_english() {
    for (tags, want) in [
        (&["ko", "en"][..], Language::Korean),
        (&["auto", "ko-KR"][..], Language::Korean),
        (&["ja", "KO"][..], Language::Korean),
        (&["ja", "auto", "EN-gb"][..], Language::English),
        (
            &["ja", "zh-Hans", "", "ko_KR", " ko"][..],
            Language::English,
        ),
        (&["en", "ko"][..], Language::English),
        (&[][..], Language::English),
    ] {
        let choices = tags.iter().map(|tag| Language::written_in(tag));
        assert_eq!(Language::first_of(choices), want, "{tags:?}");
    }
}

#[test]
fn all_twelve_mail_kinds_render_branded_light_dark_shell_and_link_policies() {
    let mut action_kinds = 0_usize;
    let mut zero_link_kinds = 0_usize;
    for kind in MailKind::ALL {
        for language in Language::ALL {
            let (content, action_url) = sample_for(kind, language);
            let ctx = format!("{kind:?}/{language:?}");
            assert!(
                !content.subject.contains(['\r', '\n']),
                "{ctx}: subject must be one line: {:?}",
                content.subject
            );
            assert!(
                content.html.starts_with(&format!(
                    "<!doctype html><html lang=\"{}\">",
                    language.tag()
                )),
                "{ctx}: missing doctype/lang prefix"
            );
            assert!(
                content.html.ends_with("</body></html>"),
                "{ctx}: missing closing html suffix"
            );
            for required in [
                "<meta name=\"color-scheme\" content=\"light dark\">",
                "<meta name=\"supported-color-schemes\" content=\"light dark\">",
                "@media (prefers-color-scheme: dark)",
                "#F9FAFC",
                "#161F38",
                "class=\"fv-brand\" translate=\"no\"",
                ">FVOCI</div>",
                "mso-hide:all",
                "aria-hidden=\"true\"",
            ] {
                assert!(
                    content.html.contains(required),
                    "{ctx}: missing {required} in {}",
                    content.html
                );
            }
            if let Some(url) = action_url {
                if language == Language::English {
                    action_kinds += 1;
                }
                let escaped = escape(&url);
                assert!(
                    content.plain.lines().any(|line| line == url),
                    "{ctx}: standalone plain URL line missing: {}",
                    content.plain
                );
                assert!(
                    content
                        .html
                        .contains(&format!("class=\"fv-btn\" href=\"{escaped}\"")),
                    "{ctx}: CTA button missing: {}",
                    content.html
                );
                assert!(
                    content
                        .html
                        .contains(&format!("class=\"fv-link\" href=\"{escaped}\"")),
                    "{ctx}: fallback copy-paste link missing: {}",
                    content.html
                );
                let hint = match language {
                    Language::Korean => {
                        "버튼이 열리지 않으면 아래 주소를 복사해 브라우저 주소창에 붙여넣어 주세요."
                    }
                    Language::English => {
                        "If the button does not open, copy and paste this link into your browser:"
                    }
                };
                assert!(
                    content.html.contains(hint),
                    "{ctx}: fallback copy-paste hint missing"
                );
            } else if kind != MailKind::PrivacyNotice {
                if language == Language::English {
                    zero_link_kinds += 1;
                }
                assert!(
                    !content.plain.contains("http"),
                    "{ctx}: zero-link mail must not contain http in plain text: {}",
                    content.plain
                );
                assert!(
                    !content.html.contains("<a "),
                    "{ctx}: zero-link mail must not contain anchor tags in HTML: {}",
                    content.html
                );
            }
        }
    }
    assert_eq!(action_kinds, 8, "8 action templates");
    assert_eq!(zero_link_kinds, 3, "3 zero-link templates");
}

/// The text part has no button to press, and what ends in a colon there or in the HTML
/// leads straight to a link or a list.
#[test]
fn every_mail_reads_right_in_both_parts_and_leaves_no_placeholder() {
    for kind in MailKind::ALL {
        for language in Language::ALL {
            let (content, _) = sample_for(kind, language);
            for unsaid in ["아래 버튼", "button below", ":\n\n"] {
                assert!(
                    !content.plain.contains(unsaid),
                    "{kind:?}/{language:?}: {unsaid:?} in {}",
                    content.plain
                );
            }
            for unsaid in ["<!--", ":</p>"] {
                assert!(
                    !content.html.contains(unsaid),
                    "{kind:?}/{language:?}: {unsaid:?} in {}",
                    content.html
                );
            }
        }
    }
}

#[test]
fn reset_messages_have_both_languages_and_escape_html() {
    for (language, subject) in [
        (Language::English, "Reset your FVOCI password"),
        (Language::Korean, "FVOCI 비밀번호 재설정"),
    ] {
        let content = Content::reset(
            &secret_link(SecretPage::ResetPassword, "secret\"<&"),
            language,
        );
        assert_eq!(content.subject, subject);
        assert!(
            content
                .plain
                .contains("https://example.test/reset-password#")
        );
        assert!(content.html.contains("&quot;&lt;&amp;"));
        assert!(!content.html.contains("secret\"<&"));
    }
}

#[test]
fn verification_messages_have_both_languages_and_name_no_workspace() {
    for (language, subject) in [
        (Language::English, "Confirm your email address for FVOCI"),
        (Language::Korean, "FVOCI 이메일 주소 확인"),
    ] {
        let content =
            Content::verification(&secret_link(SecretPage::VerifyEmail, "t<"), "a<b", language);
        assert_eq!(content.subject, subject);
        assert!(
            content
                .plain
                .contains("https://example.test/verify-email#t<")
        );
        assert!(content.html.contains("#t&lt;"), "{}", content.html);
        assert!(
            content.plain.contains("a<b"),
            "the user name: {}",
            content.plain
        );
        assert!(content.html.contains("a&lt;b"), "escaped: {}", content.html);
        let said = match language {
            Language::English => [
                "In another browser than the one you signed up in, it asks for the password you chose.",
                "If you did not sign up, ignore this message",
            ],
            Language::Korean => [
                "가입한 브라우저가 아닌 곳에서 열면 가입할 때 정한 비밀번호를 묻습니다.",
                "가입한 적이 없다면 이 메일을 무시하셔도 됩니다",
            ],
        };
        for sentence in said {
            assert!(content.plain.contains(sentence), "{}", content.plain);
        }
        assert!(
            content
                .html
                .contains(&format!("lang=\"{}\"", language.tag()))
        );
        for text in [content.subject.as_str(), &content.plain, &content.html] {
            let text = text.to_lowercase();
            for word in UNSAID {
                assert!(!text.contains(word), "{language:?}: {word} in {text}");
            }
        }
    }
}

#[test]
fn the_mails_of_a_changed_address_have_both_languages_and_name_no_workspace() {
    for language in [Language::English, Language::Korean] {
        let link = Content::email_change(
            &secret_link(SecretPage::ConfirmEmail, "t<"),
            "a<b",
            language,
        );
        assert!(
            link.plain.contains("https://example.test/confirm-email#t<"),
            "{}",
            link.plain
        );
        assert!(link.html.contains("#t&lt;"), "{}", link.html);
        let notice =
            Content::email_changed(&secret_link(SecretPage::RevertEmail, "r<"), "a<b", language);
        assert!(
            notice
                .plain
                .contains("https://example.test/revert-email#r<"),
            "the link back: {}",
            notice.plain
        );
        assert!(!notice.plain.contains('@'), "no address: {}", notice.plain);
        let reverted = Content::email_reverted("a<b", language);
        assert!(
            !reverted.plain.contains("http"),
            "no link: {}",
            reverted.plain
        );
        assert!(
            !reverted.html.contains("<a "),
            "no anchor: {}",
            reverted.html
        );
        assert!(
            !reverted.plain.contains('@'),
            "no address: {}",
            reverted.plain
        );
        for content in [&link, &notice, &reverted] {
            assert!(content.plain.contains("a<b"), "{}", content.plain);
            assert!(content.html.contains("a&lt;b"), "escaped: {}", content.html);
            assert!(
                content
                    .html
                    .contains(&format!("lang=\"{}\"", language.tag()))
            );
            for text in [content.subject.as_str(), &content.plain, &content.html] {
                let text = text.to_lowercase();
                for word in ["workspace", "워크스페이스", "my space", "내 공간"] {
                    assert!(!text.contains(word), "{language:?}: {word} in {text}");
                }
            }
        }
    }
}

#[test]
fn user_controlled_fields_escape_strictly_across_edu_quota_booking_and_passkey() {
    let hostile = "<b>R&D</b> \"Lab\"\r\n'Co'";
    let escaped = "&lt;b&gt;R&amp;D&lt;/b&gt; &quot;Lab&quot; &#39;Co&#39;";
    let edu_link = secret_link(SecretPage::ConfirmEdu, "tok\"<");
    let period = PeriodYm::of_millis(1_772_668_800_000).expect("valid period");
    let booked = Booked {
        title: hostile,
        local: "2026-03-05 14:00 – 14:20 (Asia/Seoul)".to_owned(),
        utc: "2026-03-05 05:00".to_owned(),
    };
    for language in Language::ALL {
        let edu = Content::edu_verification(&edu_link, hostile, language);
        let edu_blank = Content::edu_verification(&edu_link, " \r\n\u{200B} ", language);
        let quota = Content::form_quota("https://example.test/org/1", language, period, hostile);
        let booking = Content::booking_confirmation(language, &booked);
        let passkey = Content::passkey_added("user<1>", hostile, language);

        let unnamed = match language {
            Language::English => "activate the EDU plan for your organization.",
            Language::Korean => "아래 링크를 열어 조직의 교육(EDU) 플랜 적용을",
        };
        for text in [&edu_blank.plain, &edu_blank.html] {
            assert!(text.contains(unnamed), "{text}");
        }
        assert!(
            edu.html.contains("class=\"fv-meta\"") && !edu_blank.html.contains("class=\"fv-meta\""),
            "an organization without a name has no row: {}",
            edu_blank.html
        );
        for content in [&edu, &quota, &booking, &passkey] {
            assert!(
                !content.subject.contains(['\r', '\n']),
                "one-line subject: {:?}",
                content.subject
            );
            assert!(
                content.html.contains(escaped),
                "escaped hostile text missing: {}",
                content.html
            );
            assert!(!content.html.contains("<b>"), "{}", content.html);
            assert!(!content.html.contains("&apos;"), "{}", content.html);
        }
        assert!(passkey.html.contains("user&lt;1&gt;"), "{}", passkey.html);
    }
}

#[test]
fn invitation_privacy_notice_omits_server_internal_memory_wording_and_sits_inside_card() {
    let contact = PrivacyContact {
        policy: Some("https://example.test/privacy"),
        server: "https://example.test",
    };
    let invited = Invited {
        inviter: "Ada",
        organization: "Acme",
        place: Some(Place {
            kind: ContainerKind::Board,
            title: "Plans",
        }),
    };
    for language in Language::ALL {
        for role in [
            WorkspaceRole::Admin,
            WorkspaceRole::Member,
            WorkspaceRole::Guest,
        ] {
            let content =
                Content::invitation("https://example.test/invite/tok", language, role, &invited)
                    .with_invitation_notice("Acme", role, 7, &contact);
            for text in [&content.plain, &content.html] {
                assert!(!text.contains("서버의 메모리"), "{language:?} {role:?}");
                assert!(
                    !text.to_lowercase().contains("held in memory"),
                    "{language:?} {role:?}"
                );
            }
            let foot_at = content
                .html
                .find("class=\"fv-foot\"")
                .expect("footer inside card");
            let card_close = content
                .html
                .rfind("</td></tr></table></td></tr></table></body></html>")
                .expect("card table closing");
            assert!(
                foot_at < card_close,
                "footer must render inside the 560px card"
            );
        }
    }
}

#[test]
fn a_name_is_made_one_line_cut_to_its_length() {
    assert_eq!(one_line("  Ada \t\n Lovelace  ", 40), "Ada Lovelace");
    assert_eq!(one_line("a\u{200B}b\u{FEFF}c\u{2066}d", 40), "abcd");
    assert_eq!(one_line("x\u{2028}y\u{2029}z\u{85}w", 40), "x y z w");
    assert_eq!(one_line("\u{200B} \0 \r\n", 40), "");
    assert_eq!(one_line("한국어 이름", 40), "한국어 이름");
    assert_eq!(one_line("abcdef", 6), "abcdef", "as long as it may be");
    assert_eq!(one_line("abcdefg", 6), "abcde…", "one longer is cut");
    assert_eq!(
        one_line("abcd  fgh", 6),
        "abcd…",
        "a space is not left before the dots"
    );
    // What a display name refuses shows nothing here either (a Hangul filler, the
    // Arabic letter mark, a soft hyphen, the blank Braille pattern) and so do the tags.
    assert_eq!(
        one_line("a\u{3164}b\u{061C}c\u{00AD}d\u{2800}e\u{FFA0}f", 40),
        "abcdef"
    );
    assert_eq!(one_line("\u{3164}", 40), "", "a filler alone is no name");
    assert_eq!(
        one_line("flag 🏴\u{E0067}\u{E0062}\u{E007F}", 40),
        "flag 🏴"
    );
    let long = "가".repeat(500);
    assert_eq!(one_line(&long, 40).chars().count(), 40);
    let invited = Invited {
        inviter: &long,
        organization: &long,
        place: None,
    };
    assert!(
        invited.summary(Language::Korean).chars().count() < 120,
        "a subject stays short whatever the names are"
    );
}

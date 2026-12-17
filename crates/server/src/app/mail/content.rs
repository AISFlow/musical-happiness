//! Plain-text and HTML messages containing only public links and human-facing text.

mod account;
mod due_reminder;
mod invitation;

pub(crate) use due_reminder::DueReminderMail;
pub(crate) use invitation::{Invited, Place};

use fvoci_model::is_invisible_or_control;

use crate::app::language::Language;

/// The longest the name of an organization or a board may be in a message, in characters.
pub(super) const PLACE_LONGEST: usize = 60;

/// The text of one message, in one language.
pub(crate) struct Content {
    pub(crate) subject: String,
    pub(crate) plain: String,
    pub(crate) html: String,
    pub(crate) language: Language,
}

impl Content {
    pub(crate) fn link(
        subject: &'static str,
        intro: &str,
        ending: &str,
        link: &str,
        language: Language,
    ) -> Self {
        Self::letter(subject.to_owned(), None, intro, ending, link, language)
    }

    /// A message that leads with `lead`, if it has one (what the message is about,
    /// before the link that it brings), then says `intro`, gives `link`, and ends with
    /// `ending`.
    pub(super) fn letter(
        subject: String,
        lead: Option<&str>,
        intro: &str,
        ending: &str,
        link: &str,
        language: Language,
    ) -> Self {
        let tag = language.tag();
        let safe = escape(link);
        let (plain_lead, html_lead) = match lead {
            Some(lead) => (
                format!("{lead}\n\n"),
                format!("<p><strong>{}</strong></p>", escape(lead)),
            ),
            None => (String::new(), String::new()),
        };
        Self {
            subject,
            plain: format!("{plain_lead}{intro}\n\n{link}\n\n{ending}\n"),
            html: format!(
                "<!doctype html><html lang=\"{tag}\"><body>{html_lead}<p>{}</p><p><a href=\"{safe}\">{safe}</a></p><p>{}</p></body></html>",
                escape(intro),
                escape(ending)
            ),
            language,
        }
    }
}

/// Collapses whitespace/control characters into single spaces and ellipsizes to `longest`.
pub(super) fn one_line(name: &str, longest: usize) -> String {
    let mut line = String::with_capacity(name.len().min(longest * 4));
    let mut spaced = true;
    for c in name.chars() {
        if c.is_whitespace() || c.is_control() {
            if !spaced {
                line.push(' ');
                spaced = true;
            }
        } else if !is_invisible_or_control(c) {
            line.push(c);
            spaced = false;
        }
    }
    let line = line.trim_end();
    if line.chars().count() <= longest {
        return line.to_owned();
    }
    let kept: String = line.chars().take(longest.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// `text` as HTML text or a quoted attribute's value: `& < > "` written as quick-xml
/// writes them, and `'` as `&#39;` where it writes `&apos;`, which HTML 4 lacks and mail
/// readers that render as it did (Outlook's Word engine) show as written. Every `&` it
/// writes starts an escape, so only its own `&apos;` is rewritten.
pub(super) fn escape(text: &str) -> String {
    quick_xml::escape::escape(text).replace("&apos;", "&#39;")
}

/// Words a pre-signup or invitation message does not use: until someone has signed up
/// and works with others, the product does not name the workspace (the organization it may).
#[cfg(test)]
const UNSAID: [&str; 2] = ["workspace", "워크스페이스"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::mail::{SecretLink, SecretPage};

    /// The link to `page` of a server at `https://example.test` with `secret`.
    fn secret_link(page: SecretPage, secret: &str) -> SecretLink {
        let server: crate::config::ServerUrl = "https://example.test".parse().expect("a URL");
        SecretLink::new(&server, page, secret)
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
                    "가입한 적이 없으면 이 메일을 무시하면 됩니다",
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
            let notice = Content::email_changed(
                &secret_link(SecretPage::RevertEmail, "r<"),
                "a<b",
                language,
            );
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
}

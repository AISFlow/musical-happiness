//! The security notice mailed to an account when a new passkey is registered on it
//! (`passkey_added`): queued in the same transaction that stores the passkey, and written
//! in the account's language when its turn comes.

use fvoci_model::USERNAME_MAX_LENGTH;
use fvoci_model::passkey::PASSKEY_LABEL_MAX_CHARS;
use fvoci_store::ClaimedMail;
use serde::{Deserialize, Serialize};

use super::content::{Card, Content, DetailRow, one_line};
use super::{Letter, Mailer, Written};
use crate::app::App;
use crate::app::language::Language;
use crate::error::AppError;

/// The payload stored in `mail_outbox` for a newly registered passkey notice.
#[derive(Debug, Serialize, Deserialize)]
pub(in crate::app) struct PasskeyAddedMail {
    /// The label the user gave the new passkey.
    pub(in crate::app) label: String,
}

impl App {
    /// Writes the security notice `mail` for a newly registered passkey, in the account's
    /// language; withdrawn only once the account is gone or out of use.
    pub(super) async fn write_passkey_added(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<PasskeyAddedMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Withdrawn);
        };
        let username = match self.store().account_by_id(user_id).await {
            Ok(user) => user.username,
            Err(error) if error.is_not_found() => return Ok(Written::Withdrawn),
            Err(error) => return Err(error.into()),
        };
        let language = self.mail_language(user_id, None).await;
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: Content::passkey_added(&username, &fields.label, language),
            },
            None,
        ))
    }
}

impl Content {
    /// The security notice that a new passkey named `label` was added to `username`.
    pub(super) fn passkey_added(username: &str, label: &str, language: Language) -> Self {
        let username = one_line(username, USERNAME_MAX_LENGTH);
        let shown_label = one_line(label, PASSKEY_LABEL_MAX_CHARS);
        let (subject, heading, account_label, passkey_label, said, ending) = match language {
            Language::English => {
                let said = if shown_label.is_empty() {
                    format!("A new passkey was added to your FVOCI account {username}.")
                } else {
                    format!(
                        "A new passkey “{shown_label}” was added to your FVOCI account {username}."
                    )
                };
                (
                    "A new passkey was added to your FVOCI account",
                    "New passkey added",
                    "Account",
                    "Passkey",
                    said,
                    "If you did not add this passkey, open FVOCI directly from your usual bookmark or browser, remove it in Settings → Account and security → Passkeys, and change your password right away.",
                )
            }
            Language::Korean => {
                let said = if shown_label.is_empty() {
                    format!("FVOCI 계정 {username}에 새 패스키가 추가되었습니다.")
                } else {
                    format!(
                        "FVOCI 계정 {username}에 새 패스키 “{shown_label}”이(가) 추가되었습니다."
                    )
                };
                (
                    "FVOCI 계정에 새 패스키가 추가되었습니다",
                    "새 패스키 등록 알림",
                    "계정",
                    "패스키",
                    said,
                    "직접 추가하지 않으셨다면 평소 사용하시는 브라우저나 북마크로 FVOCI에 직접 접속해 ‘설정 → 계정·보안 → 패스키’에서 해당 패스키를 삭제하고 즉시 비밀번호를 변경해 주세요.",
                )
            }
        };
        let mut details = Vec::with_capacity(2);
        if !username.is_empty() {
            details.push(DetailRow {
                label: account_label,
                value: &username,
            });
        }
        if !shown_label.is_empty() {
            details.push(DetailRow {
                label: passkey_label,
                value: &shown_label,
            });
        }
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &said,
            paragraphs: &[&said],
            details: &details,
            action: None,
            ending: Some(ending),
            plain_lead: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_username_is_shown_whole_in_the_sentence_and_in_the_row() {
        let longest = "a".repeat(USERNAME_MAX_LENGTH);
        for language in Language::ALL {
            let content = Content::passkey_added(&longest, "YubiKey", language);
            let row = match language {
                Language::English => format!("Account: {longest}\n"),
                Language::Korean => format!("계정: {longest}\n"),
            };
            assert!(content.plain.contains(&row), "{}", content.plain);
            assert_eq!(content.plain.matches(&longest).count(), 2, "{language:?}");
            for text in [&content.plain, &content.html] {
                assert!(!text.contains('…'), "{language:?}: {text}");
            }
        }
    }

    #[test]
    fn passkey_added_notice_supports_both_languages_and_escapes_html() {
        for language in [Language::English, Language::Korean] {
            let content = Content::passkey_added("a<b", "<b>YubiKey\r\n5C</b>", language);
            assert!(
                !content.subject.contains('\r') && !content.subject.contains('\n'),
                "subject must stay one line: {:?}",
                content.subject
            );
            assert!(content.plain.contains("a<b"), "{}", content.plain);
            assert!(
                content.plain.contains("<b>YubiKey 5C</b>"),
                "{}",
                content.plain
            );
            assert!(!content.plain.contains("http"), "{}", content.plain);
            assert!(!content.html.contains("<a "), "{}", content.html);
            assert!(content.html.contains("a&lt;b"), "{}", content.html);
            assert!(
                content.html.contains("&lt;b&gt;YubiKey 5C&lt;/b&gt;"),
                "{}",
                content.html
            );
            assert!(!content.html.contains("<b>"), "{}", content.html);
            assert!(
                content
                    .html
                    .contains(&format!("lang=\"{}\"", language.tag())),
                "{}",
                content.html
            );
            for text in [content.subject.as_str(), &content.plain, &content.html] {
                let lower = text.to_lowercase();
                for word in ["workspace", "워크스페이스"] {
                    assert!(!lower.contains(word), "{language:?}: {word} in {text}");
                }
            }
        }
    }
}

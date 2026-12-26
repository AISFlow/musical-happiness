//! Account security, identity, and EDU verification mail templates.

use super::{Action, Card, Content, DetailRow, PLACE_LONGEST, one_line};
use crate::app::language::Language;
use crate::app::mail::SecretLink;

impl Content {
    /// Builds the password-reset email carrying a single-use secret link.
    pub(crate) fn reset(link: &SecretLink, language: Language) -> Self {
        let (subject, heading, button, intro, ending) = match language {
            Language::English => (
                "Reset your FVOCI password",
                "Reset your password",
                "Choose a new password",
                "Open the link below to choose a new password.",
                "This link expires in one hour and can be used once. If you did not ask for it, ignore this message.",
            ),
            Language::Korean => (
                "FVOCI 비밀번호 재설정",
                "비밀번호 재설정",
                "새 비밀번호 설정",
                "아래 링크를 열어 새 비밀번호를 설정해 주세요.",
                "이 링크는 1시간 동안 한 번만 사용할 수 있습니다. 요청한 적이 없다면 이 메일을 무시하셔도 됩니다.",
            ),
        };
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: intro,
            paragraphs: &[intro],
            details: &[],
            action: Some(Action {
                label: button,
                url: link.as_str(),
            }),
            ending: Some(ending),
            plain_lead: None,
        })
    }

    /// The link that confirms the address of a registration, which signs its person in
    /// as `username`: named, so that who did not sign up sees whose registration it is.
    pub(crate) fn verification(link: &SecretLink, username: &str, language: Language) -> Self {
        let (subject, heading, button, intro, ending) = match language {
            Language::English => (
                "Confirm your email address for FVOCI",
                "Confirm your email address",
                "Confirm email address",
                format!(
                    "Open the link below to confirm your email address and sign in as {username}."
                ),
                "This link expires in 24 hours and can be used once. In another browser than the one you signed up in, it asks for the password you chose. If you did not sign up, ignore this message: the sign-up is removed after seven days.",
            ),
            Language::Korean => (
                "FVOCI 이메일 주소 확인",
                "이메일 주소 확인",
                "이메일 주소 확인",
                format!(
                    "아래 링크를 열어 이메일 주소를 확인하고 {username}(으)로 로그인해 주세요."
                ),
                "이 링크는 24시간 동안 한 번만 사용할 수 있습니다. 가입한 브라우저가 아닌 곳에서 열면 가입할 때 정한 비밀번호를 묻습니다. 가입한 적이 없다면 이 메일을 무시하셔도 됩니다. 확인하지 않은 가입은 7일 뒤 지워집니다.",
            ),
        };
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &[],
            action: Some(Action {
                label: button,
                url: link.as_str(),
            }),
            ending: Some(ending),
            plain_lead: None,
        })
    }

    /// The link that makes the address it is mailed to the address of the account
    /// `username`: named, so that who did not ask sees whose account it is.
    pub(crate) fn email_change(link: &SecretLink, username: &str, language: Language) -> Self {
        let (subject, heading, button, intro, ending) = match language {
            Language::English => (
                "Confirm your new email address for FVOCI",
                "Confirm your new email address",
                "Confirm new email address",
                format!(
                    "Open the link below to make this the email address of the FVOCI account {username}."
                ),
                "This link expires in 24 hours and can be used once. Until it is used, the account keeps the address it has. If you did not ask for this, ignore this message: nothing changes.",
            ),
            Language::Korean => (
                "FVOCI 새 이메일 주소 확인",
                "새 이메일 주소 확인",
                "새 이메일 주소 확인",
                format!(
                    "아래 링크를 열어 이 주소를 FVOCI 계정 {username}의 새 이메일 주소로 확인해 주세요."
                ),
                "이 링크는 24시간 동안 한 번만 사용할 수 있습니다. 확인을 마치기 전까지 계정의 주소는 그대로 유지됩니다. 요청한 적이 없다면 이 메일을 무시하셔도 됩니다. 아무것도 바뀌지 않습니다.",
            ),
        };
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &[],
            action: Some(Action {
                label: button,
                url: link.as_str(),
            }),
            ending: Some(ending),
            plain_lead: None,
        })
    }

    /// The notice to the address the account `username` had, that it is the account's
    /// no more, with the link that gives the account that address back (`link`), for
    /// a change its owner did not make. It names nothing of the new address: whoever
    /// reads the old mailbox learns that the address changed, not where to.
    pub(crate) fn email_changed(link: &SecretLink, username: &str, language: Language) -> Self {
        let (subject, heading, button, intro, ending) = match language {
            Language::English => (
                "The email address of your FVOCI account was changed",
                "Email address changed",
                "Restore this email address",
                format!(
                    "The email address of the FVOCI account {username} was changed. This address is no longer the account's: mail for it, a password reset link too, goes to the new address from now on. If you did not change it, somebody else may know the account's password. Open the link below to give the account this address back and sign it out everywhere."
                ),
                "The link works for seven days and once, and opening it changes nothing until you press the button on its page. If you changed the address yourself, ignore this message.",
            ),
            Language::Korean => (
                "FVOCI 계정의 이메일 주소가 바뀌었습니다",
                "계정 이메일 주소 변경 알림",
                "이메일 주소 되돌리기",
                format!(
                    "FVOCI 계정 {username}의 이메일 주소가 바뀌었습니다. 이 주소는 더 이상 계정의 주소가 아니며, 비밀번호 재설정 링크를 비롯한 계정 메일은 이제 새 주소로 발송됩니다. 직접 바꾸지 않으셨다면 다른 사람이 계정 비밀번호를 알고 있을 수 있습니다. 아래 링크를 열어 계정 주소를 이 주소로 되돌리고 모든 기기에서 로그아웃해 주세요."
                ),
                "이 링크는 7일 동안 한 번만 사용할 수 있으며, 링크를 열기만 해서는 아무것도 바뀌지 않고 열린 화면의 버튼을 눌러야 적용됩니다. 직접 바꾸셨다면 이 메일을 무시하셔도 됩니다.",
            ),
        };
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &[],
            action: Some(Action {
                label: button,
                url: link.as_str(),
            }),
            ending: Some(ending),
            plain_lead: None,
        })
    }

    /// The notice to the address the account `username` had until a revert link mailed
    /// to an earlier address was used. It names nothing of the address the account has
    /// now (nor whether the earlier address was restored or cleared), and carries no link.
    pub(crate) fn email_reverted(username: &str, language: Language) -> Self {
        let (subject, heading, said, ending) = match language {
            Language::English => (
                "The email address of your FVOCI account was changed back",
                "Email address change undone",
                format!(
                    "A link mailed to an earlier address of the FVOCI account {username} was used to undo an email change. This address is no longer the account's, the account was signed out everywhere, passkeys and sign-in identities added after the change were removed, and its password works no more until it is reset."
                ),
                "If you did not ask for this, whoever reads the account's earlier address did: ask an administrator of your organization, or the operator of the server, for help.",
            ),
            Language::Korean => (
                "FVOCI 계정의 이메일 주소 변경이 되돌려졌습니다",
                "이메일 주소 변경 되돌림 안내",
                format!(
                    "예전 주소로 보낸 복구 링크를 통해 FVOCI 계정 {username}의 이메일 주소 변경이 되돌려졌습니다. 이 주소는 더 이상 계정의 주소가 아니며, 계정은 모든 기기에서 로그아웃되었고 변경 뒤에 추가된 패스키와 로그인 수단은 제거되었으며 비밀번호는 재설정할 때까지 사용할 수 없습니다."
                ),
                "직접 요청하지 않으셨다면 계정의 예전 주소를 확인하는 사람이 되돌린 것입니다. 조직 관리자나 서버 운영자에게 도움을 요청해 주세요.",
            ),
        };
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &said,
            paragraphs: &[&said],
            details: &[],
            action: None,
            ending: Some(ending),
            plain_lead: None,
        })
    }

    /// Builds the localized EDU verification email carrying the single-use confirmation link.
    pub(crate) fn edu_verification(link: &SecretLink, org_name: &str, language: Language) -> Self {
        let org = one_line(org_name, PLACE_LONGEST);
        let (subject, heading, org_label, button, intro, ending) = match language {
            Language::Korean => (
                "FVOCI 교육(EDU) 플랜 인증",
                "교육(EDU) 플랜 이메일 인증",
                "조직",
                "교육 플랜 인증 완료",
                format!(
                    "아래 링크를 열어 {}조직의 교육(EDU) 플랜 적용을 완료해 주세요. \
                     이 링크는 24시간 동안 한 번만 사용할 수 있습니다.",
                    if org.is_empty() {
                        String::new()
                    } else {
                        format!("“{org}” ")
                    }
                ),
                "이 요청을 하지 않으셨다면 이 메일을 무시하셔도 됩니다.",
            ),
            Language::English => (
                "Verify your academic email for FVOCI EDU",
                "Verify your academic email",
                "Organization",
                "Verify academic email",
                format!(
                    "Open the link below to activate the EDU plan for {}. \
                     This link works once and expires after 24 hours.",
                    if org.is_empty() {
                        "your organization".to_owned()
                    } else {
                        format!("“{org}”")
                    }
                ),
                "If you did not request EDU verification, you can ignore this email.",
            ),
        };
        let named = [DetailRow {
            label: org_label,
            value: &org,
        }];
        Self::card(Card {
            language,
            subject: subject.to_owned(),
            heading,
            preheader: &intro,
            paragraphs: &[&intro],
            // An organization that was given no name has no row.
            details: if org.is_empty() { &[] } else { &named },
            action: Some(Action {
                label: button,
                url: link.as_str(),
            }),
            ending: Some(ending),
            plain_lead: None,
        })
    }
}

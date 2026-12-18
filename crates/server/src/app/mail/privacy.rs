//! What the Personal Information Protection Act asks mail to say: an invitation's
//! notice of where its address came from and what is kept of it (Article 20), and the
//! yearly notice of how an account's data was collected, used and given (Article 20-2).
//! Every name a person wrote is made one plain line first, and escaped in the HTML only.

use fvoci_model::{CollectionSource, TimeZone, WorkspaceRole, day_at};

use super::content::{Content, PLACE_LONGEST, escape, layout, one_line};
use crate::app::language::Language;
use crate::error::AppError;

/// What the yearly notice says of the personal data given to third parties (PIPA Article
/// 20-2): the operator's word (`privacy_notice_provision`), since only they know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Provision {
    /// None was given to a third party.
    None,
    /// The operator's record of what was given, to whom, for what and which items, as
    /// an absolute URL.
    Record(String),
}

/// Where a person asks to have the processing of their data stopped, or their data
/// deleted (Article 37): the privacy policy, or else the operator of the server.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PrivacyContact<'a> {
    /// The privacy policy (`privacy_url`), as an absolute URL; `None` if there is none.
    pub(crate) policy: Option<&'a str>,
    /// The server's address (`server_url`), whose operator is asked without a policy.
    pub(crate) server: &'a str,
}

/// One paragraph of a message: its text, and the link it ends with, if any.
struct Paragraph {
    text: String,
    link: Option<String>,
}

impl Paragraph {
    fn of(text: String) -> Self {
        Self { text, link: None }
    }

    fn linking(text: String, link: &str) -> Self {
        Self {
            text,
            link: Some(link.to_owned()),
        }
    }

    fn plain(&self) -> String {
        match &self.link {
            Some(link) => format!("{}\n{link}", self.text),
            None => self.text.clone(),
        }
    }

    fn body_html(&self) -> String {
        self.render_html(
            "class=\"fv-body\" style=\"margin:0 0 14px;font-size:15px;line-height:1.65;color:#334155;\"",
        )
    }

    fn footer_html(&self) -> String {
        self.render_html("style=\"margin:0 0 10px;\"")
    }

    fn render_html(&self, attrs: &str) -> String {
        let text = escape(&self.text).replace('\n', "<br>");
        match &self.link {
            Some(link) => {
                let safe = escape(link);
                format!(
                    "<p {attrs}>{text}<br><a class=\"fv-link\" href=\"{safe}\" \
                     style=\"color:#161F38;word-break:break-all;\">{safe}</a></p>"
                )
            }
            None => format!("<p {attrs}>{text}</p>"),
        }
    }
}

impl PrivacyContact<'_> {
    /// The paragraph that says where to ask, in `language`.
    fn paragraph(&self, language: Language, asking: &str) -> Paragraph {
        match (self.policy, language) {
            (Some(policy), Language::English) => Paragraph::linking(
                format!("{asking} Whom to ask is in the privacy policy:"),
                policy,
            ),
            (Some(policy), Language::Korean) => Paragraph::linking(
                format!("{asking} 요청할 곳은 개인정보 처리방침에 있습니다:"),
                policy,
            ),
            (None, Language::English) => Paragraph::linking(
                format!("{asking} Ask the operator of this server:"),
                self.server,
            ),
            (None, Language::Korean) => Paragraph::linking(
                format!("{asking} 이 서버의 운영자에게 요청해 주세요:"),
                self.server,
            ),
        }
    }
}

impl Content {
    /// The message with the notice of PIPA Article 20 after it: who entered the address
    /// it was sent to (a person in `organization`, as the message names it),
    /// that it may be ignored, what is kept of the address for a link of `role`
    /// (including `kept_days` retention in `mail_outbox` after the message's outcome),
    /// and where to ask for the processing to stop or the address to go.
    pub(crate) fn with_invitation_notice(
        mut self,
        organization: &str,
        role: WorkspaceRole,
        kept_days: u64,
        contact: &PrivacyContact<'_>,
    ) -> Self {
        let language = self.language;
        let name = one_line(organization, PLACE_LONGEST);
        let (why, kept, asking) = match language {
            Language::English => (
                format!(
                    "Why you received this: a person in {} entered this address to invite you. If you were not expecting it, simply ignore this message.",
                    if name.is_empty() {
                        "an organization"
                    } else {
                        &name
                    }
                ),
                match role {
                    WorkspaceRole::Guest => format!(
                        "This address is kept with the one-use link made for you, so that the organization's administrators see it among their invitations, and so that an account made through this link at this address is told which organization gave the address. It stays as long as the board or wiki the link leads to does, and goes when an account of this address is erased or you ask. For delivery, it is also kept with the message in the mail outbox until the message is sent or given up, and deleted {kept_days} days after that; a temporary count used to prevent excessive invitations to one address is cleared after an hour."
                    ),
                    WorkspaceRole::Admin | WorkspaceRole::Member => format!(
                        "This address is used only to deliver this invitation: it is kept with the message until the message is sent or given up, and deleted {kept_days} days after that. A temporary count used to prevent excessive invitations to one address is cleared after an hour."
                    ),
                },
                "To have the processing of this address stopped or the address deleted (Personal Information Protection Act, Articles 20 and 37):",
            ),
            Language::Korean => (
                format!(
                    "이 메일을 받은 이유: {}에 속한 사람이 초대하려고 이 주소를 입력했습니다. 초대를 기다리지 않으셨다면 이 메일을 무시하셔도 됩니다.",
                    if name.is_empty() {
                        "어느 조직"
                    } else {
                        &name
                    }
                ),
                match role {
                    WorkspaceRole::Guest => format!(
                        "이 주소는 받는 분을 위해 만든 1회용 링크와 함께 저장됩니다. 그 조직의 관리자가 초대 목록에서 보고, 이 링크로 이 주소의 계정을 만들면 어느 조직이 이 주소를 주었는지 그 계정에 알리기 위해서입니다. 링크가 이끄는 보드나 위키가 남아 있는 동안 보관되며, 이 주소의 계정이 삭제되거나 요청하면 지웁니다. 발송을 위해 메일 보낼함에도 메일이 보내지거나 보내기를 그만둘 때까지 두고 그 {kept_days}일 뒤에 지우며, 한 주소로의 과다 발송을 막기 위한 발송 횟수 확인 기록은 1시간 뒤에 지웁니다."
                    ),
                    WorkspaceRole::Admin | WorkspaceRole::Member => format!(
                        "이 주소는 이 초대를 전하는 데에만 씁니다. 메일이 보내지거나 보내기를 그만둘 때까지 메일과 함께 두고, 그 {kept_days}일 뒤에 지웁니다. 한 주소로의 과다 발송을 막기 위한 발송 횟수 확인 기록은 1시간 뒤에 지웁니다."
                    ),
                },
                "이 주소의 처리 정지나 삭제를 바라면(개인정보 보호법 제20조·제37조):",
            ),
        };
        let paragraphs = [
            Paragraph::of(why),
            Paragraph::of(kept),
            contact.paragraph(language, asking),
        ];
        self.add_footer(&paragraphs);
        self
    }

    /// Ends the message with `paragraphs`, after a rule: in the text after a line of
    /// dashes, and in the HTML inside the branded card footer slot.
    fn add_footer(&mut self, paragraphs: &[Paragraph]) {
        let plain: Vec<String> = paragraphs.iter().map(Paragraph::plain).collect();
        self.plain = format!("{}\n--\n{}\n", self.plain.trim_end(), plain.join("\n\n"));
        let html: String = paragraphs.iter().map(Paragraph::footer_html).collect();
        self.append_html_footer(&html);
    }

    /// The yearly notice of how the account's data was collected, used and given
    /// (Article 20-2), in the person's language, or in Korean and then English for one
    /// who chose none.
    ///
    /// # Errors
    ///
    /// Returns an error for a source whose time has no day of the calendar.
    pub(crate) fn annual_privacy_notice(
        notice: &AnnualNotice<'_>,
        language: Option<Language>,
    ) -> Result<Self, AppError> {
        let languages: &[Language] = match language {
            Some(Language::English) => &[Language::English],
            Some(Language::Korean) => &[Language::Korean],
            None => &[Language::Korean, Language::English],
        };
        let subjects: Vec<String> = languages
            .iter()
            .map(|language| notice.subject(*language))
            .collect();
        let parts: Vec<Vec<Paragraph>> = languages
            .iter()
            .map(|language| notice.paragraphs(*language))
            .collect::<Result<_, AppError>>()?;
        let plain: Vec<String> = parts
            .iter()
            .map(|part| {
                let texts: Vec<String> = part.iter().map(Paragraph::plain).collect();
                texts.join("\n\n")
            })
            .collect();
        let html: Vec<String> = subjects
            .iter()
            .zip(&parts)
            .enumerate()
            .map(|(index, (heading, part))| {
                let tag = if index == 0 { "h1" } else { "h2" };
                let margin = if index == 0 {
                    "margin:12px 0 12px;font-size:20px;"
                } else {
                    "margin:16px 0 12px;font-size:18px;"
                };
                let body: String = part.iter().map(Paragraph::body_html).collect();
                format!(
                    "<{tag} class=\"fv-h1\" style=\"{margin}line-height:1.4;font-weight:600;\
                     color:#0F172A;\">{}</{tag}>{body}",
                    escape(heading)
                )
            })
            .collect();
        let first = languages.first().copied().unwrap_or(Language::English);
        let subject = subjects.join(" / ");
        let preheader = parts
            .first()
            .and_then(|part| part.first())
            .map_or(subject.as_str(), |paragraph| paragraph.text.as_str());
        Ok(Self {
            html: layout::document_shell(first, &subject, preheader, &html.join("<hr>")),
            subject,
            plain: format!("{}\n", plain.join("\n\n----\n\n")),
            language: first,
        })
    }
}

/// What the yearly notice tells one account.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AnnualNotice<'a> {
    /// The calendar year the notice is of.
    pub(crate) year: i32,
    /// Where the account's data came from, oldest first.
    pub(crate) sources: &'a [CollectionSource],
    /// The privacy part of the account's settings, as an absolute URL.
    pub(crate) settings: &'a str,
    /// Where to ask for the processing to stop.
    pub(crate) contact: PrivacyContact<'a>,
    /// What was given to third parties.
    pub(crate) provision: &'a Provision,
}

impl AnnualNotice<'_> {
    fn subject(&self, language: Language) -> String {
        match language {
            Language::English => format!(
                "Your {} notice of how FVOCI uses your personal data",
                self.year
            ),
            Language::Korean => format!("{}년 FVOCI 개인정보 이용·제공 내역 안내", self.year),
        }
    }

    fn paragraphs(&self, language: Language) -> Result<Vec<Paragraph>, AppError> {
        let mut paragraphs = Vec::new();
        let (lead, purposes, items, sources) = match language {
            Language::English => (
                format!(
                    "This is your {} notice: once a year we tell you how your personal data is collected, used and shared, as the Personal Information Protection Act (Article 20-2) asks.",
                    self.year
                ),
                "Why we process it: to keep your account and give you the service you use with it (signing in, the boards, wikis and other content of your organizations, and the notifications and mail you asked for), to keep the service secure, and to meet our duties under the law.",
                "What we process: your account (name, handle, email address and a digest of your password), your settings and consents, the devices and times of your sessions, what you write and upload in your organizations, and the records the law asks us to keep.",
                "Where your data came from:",
            ),
            Language::Korean => (
                format!(
                    "{}년 안내입니다. 개인정보 보호법 제20조의2에 따라 해마다 한 번, 개인정보를 어떻게 수집·이용·제공하는지 알려 드립니다.",
                    self.year
                ),
                "처리 목적: 계정을 유지하고 그 계정으로 쓰는 서비스(로그인, 조직의 보드·위키 등의 콘텐츠, 요청한 알림과 메일)를 제공하며, 서비스를 안전하게 지키고 법이 정한 의무를 다하기 위해서입니다.",
                "처리하는 항목: 계정(이름, 핸들, 이메일 주소, 비밀번호의 다이제스트), 설정과 동의 기록, 세션의 기기와 시각, 조직에서 작성하고 올린 것, 법이 보관을 요구하는 기록입니다.",
                "개인정보를 받은 곳:",
            ),
        };
        paragraphs.push(Paragraph::of(lead));
        paragraphs.push(Paragraph::of(purposes.to_owned()));
        paragraphs.push(Paragraph::of(items.to_owned()));
        paragraphs.push(self.processors(language));
        paragraphs.push(self.provision(language));
        let lines: Vec<String> = self
            .sources
            .iter()
            .map(|source| Ok(format!("- {}", source_line(source, language)?)))
            .collect::<Result<_, AppError>>()?;
        paragraphs.push(Paragraph::of(format!("{sources}\n{}", lines.join("\n"))));
        paragraphs.push(Paragraph::linking(
            match language {
                Language::English => "You can read all of this at any time, and download your data, in the privacy part of your account settings:",
                Language::Korean => "이 내용은 계정 설정의 개인정보 화면에서 언제든 확인하고 내려받을 수 있습니다:",
            }
            .to_owned(),
            self.settings,
        ));
        paragraphs.push(self.contact.paragraph(
            language,
            match language {
                Language::English => "You may have the processing of your data stopped (Article 37), or delete your account yourself in your account settings.",
                Language::Korean => "개인정보의 처리 정지(제37조)를 요구하거나, 계정 설정에서 계정을 직접 삭제할 수 있습니다.",
            },
        ));
        Ok(paragraphs)
    }

    /// What was given to third parties: nothing, or what the operator's record lists.
    fn provision(&self, language: Language) -> Paragraph {
        match (self.provision, language) {
            (Provision::None, Language::English) => Paragraph::of(
                "Provision to third parties: we provided your personal data to no third party.".to_owned(),
            ),
            (Provision::None, Language::Korean) => {
                Paragraph::of("제3자 제공: 제3자에게 제공한 개인정보가 없습니다.".to_owned())
            }
            (Provision::Record(record), Language::English) => Paragraph::linking(
                "Provision to third parties: whom we provided your personal data to, for what purpose, and which items, is in this record:".to_owned(),
                record,
            ),
            (Provision::Record(record), Language::Korean) => Paragraph::linking(
                "제3자 제공: 개인정보를 제공받은 자, 그 이용 목적과 제공한 항목은 다음 기록에 있습니다:".to_owned(),
                record,
            ),
        }
    }

    /// Who else processes the data and where: the privacy policy lists the processors
    /// and any transfer abroad.
    fn processors(&self, language: Language) -> Paragraph {
        match (self.contact.policy, language) {
            (Some(policy), Language::English) => Paragraph::linking(
                "Who else processes it: the processors we entrust it to, and any transfer abroad, are listed in the privacy policy:".to_owned(),
                policy,
            ),
            (Some(policy), Language::Korean) => Paragraph::linking(
                "처리 위탁과 국외 이전: 수탁자와 국외 이전 내역은 개인정보 처리방침에 있습니다:".to_owned(),
                policy,
            ),
            (None, Language::English) => Paragraph::linking(
                "Who else processes it: ask the operator of this server for the processors it entrusts your data to and any transfer abroad:".to_owned(),
                self.contact.server,
            ),
            (None, Language::Korean) => Paragraph::linking(
                "처리 위탁과 국외 이전: 수탁자와 국외 이전 내역은 이 서버의 운영자에게 문의해 주세요:".to_owned(),
                self.contact.server,
            ),
        }
    }
}

/// One source of the account's data, as a line of the notice.
fn source_line(source: &CollectionSource, language: Language) -> Result<String, AppError> {
    let day = day_at(source.first_at(), &TimeZone::default()).ok_or_else(|| {
        AppError::internal(format!(
            "the time {} of a source has no day",
            source.first_at()
        ))
    })?;
    let org = |name: Option<&str>| {
        let name = one_line(name.unwrap_or_default(), PLACE_LONGEST);
        match (name.is_empty(), language) {
            (false, _) => name,
            (true, Language::English) => "An organization".to_owned(),
            (true, Language::Korean) => "어느 조직".to_owned(),
        }
    };
    Ok(match (source, language) {
        (CollectionSource::Direct(_), Language::English) => {
            format!(
                "You gave it yourself when you made your account ({day}), for your account and the service."
            )
        }
        (CollectionSource::Direct(_), Language::Korean) => {
            format!("계정을 만들면서 직접 입력했습니다({day}). 계정과 서비스 제공에 씁니다.")
        }
        (CollectionSource::Invitation(from), Language::English) => format!(
            "{} invited you ({day}): a person in that organization entered your email address to deliver the invitation.",
            org(from.organization.as_deref())
        ),
        (CollectionSource::Invitation(from), Language::Korean) => format!(
            "{}의 초대({day}): 그 조직에 속한 사람이 초대를 전하려고 이메일 주소를 입력했습니다.",
            org(from.organization.as_deref())
        ),
        (CollectionSource::Oidc(from), Language::English) => format!(
            "The sign-in provider of {}{} gave who you are there, your name and your email address, first on {day}, to sign you in.",
            org(from.organization.as_deref()),
            provider_host(from.issuer.as_deref())
                .map_or_else(String::new, |host| format!(" ({host})"))
        ),
        (CollectionSource::Oidc(from), Language::Korean) => format!(
            "{}의 로그인 공급자{}가 로그인을 위해 그곳의 식별자, 이름, 이메일 주소를 주었습니다(처음 {day}).",
            org(from.organization.as_deref()),
            provider_host(from.issuer.as_deref())
                .map_or_else(String::new, |host| format!("({host})"))
        ),
    })
}

/// The host of a provider's issuer, which names the provider: providers have no other
/// name the server keeps. An issuer that is no URL with a host is named as it is.
fn provider_host(issuer: Option<&str>) -> Option<String> {
    let issuer = issuer?;
    let host = match reqwest::Url::parse(issuer) {
        Ok(url) => url.host_str().map(str::to_owned),
        Err(error) => {
            tracing::debug!(%error, issuer, "an issuer that is no URL is named as it is");
            None
        }
    };
    Some(one_line(host.as_deref().unwrap_or(issuer), PLACE_LONGEST))
}

#[cfg(test)]
mod tests;

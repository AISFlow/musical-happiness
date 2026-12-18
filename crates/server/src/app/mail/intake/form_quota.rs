//! The message that tells an administrator of an organization that its forms took the
//! month's cap of its plan (`form_quota`): queued with the card that took it, once a
//! month, and written as its turn comes while its recipient is still an administrator
//! at the address it goes to.

use fvoci_model::PeriodYm;
use fvoci_store::ClaimedMail;
use serde::Deserialize;

use crate::app::App;
use crate::app::language::Language;
use crate::app::mail::content::{Action, Card, Content, DetailRow, one_line};
use crate::app::mail::{Letter, Mailer, Written};
use crate::auth::now_millis;
use crate::error::AppError;

/// The payload the store queues the message with (`entitlements::alert`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FormQuotaMail {
    /// The month whose cap the forms took.
    period: PeriodYm,
    /// The language of the recipient's settings, if any.
    language: String,
}

impl App {
    /// Writes the notice `mail`: withdrawn once its month is over, or its recipient is
    /// no longer an administrator in use of the organization, or has another address.
    pub(in crate::app::mail) async fn write_form_quota(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<FormQuotaMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some(user_id) = mail.user_id.as_deref() else {
            return Ok(Written::Unreadable);
        };
        if PeriodYm::of_millis(now_millis()).ok() != Some(fields.period) {
            return Ok(Written::Withdrawn);
        }
        if !self
            .store()
            .administers_at(user_id, &mail.recipient)
            .await?
        {
            return Ok(Written::Withdrawn);
        }
        let plan = match self.store().org_plan().await {
            Ok(plan) => plan,
            Err(error) if error.is_not_found() => return Ok(Written::Withdrawn),
            Err(error) => return Err(error.into()),
        };
        let language = Language::first_of([Language::written_in(&fields.language)]);
        let link = self
            .settings()
            .server_url()
            .at(&format!("/org/{}", plan.org_id));
        let content = Content::form_quota(&link, language, fields.period, &plan.name);
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content,
            },
            None,
        ))
    }
}

impl Content {
    /// The notice that the forms of `org_name` took the cap of `period`: they take a
    /// tenth more, then none until the next month, whose start is told in UTC.
    pub(in crate::app::mail) fn form_quota(
        link: &str,
        language: Language,
        period: PeriodYm,
        org_name: &str,
    ) -> Self {
        let resets = period
            .resets_at()
            .strftime("%Y-%m-%d %H:%M UTC")
            .to_string();
        let period_text = period.to_string();
        let org = one_line(org_name, 80);
        let (subject, intro, ending, org_label, period_label, resets_label, button) = match language
        {
            Language::Korean => {
                let prefix = if org.is_empty() {
                    "조직의".to_owned()
                } else {
                    format!("{org} 조직의")
                };
                let title = if org.is_empty() {
                    format!("양식 응답이 이번 달 한도에 이르렀습니다 ({period})")
                } else {
                    format!("[{org}] 양식 응답이 이번 달 한도에 이르렀습니다 ({period})")
                };
                (
                    title,
                    format!(
                        "{prefix} 양식이 요금제의 {period} 응답 한도에 이르렀습니다. 한도의 \
                         10%까지는 더 받고, 그 뒤의 응답은 새 달이 시작되는 {resets}까지 받지 \
                         않습니다."
                    ),
                    "조직 설정의 사용량 화면에서 자세한 내역을 확인해 주세요.",
                    "조직",
                    "대상 기간",
                    "한도 초기화",
                    "조직 사용량 확인",
                )
            }
            Language::English => {
                let owner = if org.is_empty() {
                    "your organization"
                } else {
                    org.as_str()
                };
                let title = if org.is_empty() {
                    format!("Your forms reached this month's limit ({period})")
                } else {
                    format!("[{org}] Your forms reached this month's limit ({period})")
                };
                (
                    title,
                    format!(
                        "The forms of {owner} reached its plan's limit of responses for \
                         {period}. They take up to 10% more; after that, responses are refused \
                         until the new month starts at {resets}."
                    ),
                    "You can see the usage in your organization's settings.",
                    "Organization",
                    "Period",
                    "Resets at",
                    "View organization usage",
                )
            }
        };
        let mut details = Vec::with_capacity(3);
        if !org.is_empty() {
            details.push(DetailRow {
                label: org_label,
                value: &org,
            });
        }
        details.push(DetailRow {
            label: period_label,
            value: &period_text,
        });
        details.push(DetailRow {
            label: resets_label,
            value: &resets,
        });
        Self::card(Card {
            language,
            subject: subject.clone(),
            heading: &subject,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &details,
            action: Some(Action {
                label: button,
                url: link,
            }),
            ending: Some(ending),
            plain_lead: Some(&subject),
        })
    }
}

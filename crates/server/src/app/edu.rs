//! EDU self-service academic verification and cursor-based organization audit-log export.
//!
//! Raw academic email addresses are never stored on EDU verification tables: only an
//! HMAC-SHA256 digest derived from `FVOCI_SECRET_KEY` under purpose
//! [`EDU_ADDRESS_PURPOSE`] (`"edu-verification-address/v1"`) is persisted, and the
//! transient `mail_outbox.recipient` is scrubbed once the verification mail finishes.

use std::net::IpAddr;
use std::time::Duration;

use aws_lc_rs::hmac;
use fvoci_model::{
    AcademicEmail, AuditRecord, CompleteEduVerification, MailKind, RequestEduVerification, new_id,
};
use fvoci_store::{
    AuditExportCutoff, ClaimedMail, EduConfirmOutcome, EduRequestOutcome, EduRequestRefusal,
    EduVerificationRequest, MailRenewal, NewMail, ServerFence,
};

use super::App;
use super::language::Language;
use super::mail::{Content, Letter, Mailer, SecretLink, SecretPage, Written};
use super::password_reset::InLanguage;
use crate::auth::now_millis;
use crate::auth::secret::{new_secret, token_digest};
use crate::error::{AppError, Reason};

/// Key-derivation purpose for the keyed HMAC-SHA256 digest of academic email addresses.
pub(crate) const EDU_ADDRESS_PURPOSE: &str = "edu-verification-address/v1";

/// Wait suggested when an account or address hits the hourly verification-mail quota.
const EDU_QUOTA_WAIT: Duration = Duration::from_hours(1);

/// Application-layer cursor bounding and paginating a streamed organization audit export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditExportCursor {
    /// Timestamp of the boundary record in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Identifier of the boundary record.
    pub id: String,
}

impl From<AuditExportCutoff> for AuditExportCursor {
    fn from(value: AuditExportCutoff) -> Self {
        Self {
            created_at: value.created_at,
            id: value.id,
        }
    }
}

impl From<&AuditExportCursor> for AuditExportCutoff {
    fn from(value: &AuditExportCursor) -> Self {
        Self {
            created_at: value.created_at,
            id: value.id.clone(),
        }
    }
}

impl App {
    /// Computes the keyed HMAC-SHA256 hex digest of an academic address's sub-address-folded
    /// digest key under `FVOCI_SECRET_KEY` derived with [`EDU_ADDRESS_PURPOSE`].
    fn edu_address_digest(&self, digest_key: &str) -> Result<String, AppError> {
        let secret = self.config().secret_key.as_ref().ok_or_else(|| {
            AppError::conflict("a server secret_key is required to verify academic email addresses")
                .with_reason(Reason::SecretKeyRequired)
        })?;
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret.derive(EDU_ADDRESS_PURPOSE));
        Ok(fvoci_model::lower_hex(
            hmac::sign(&key, digest_key.as_bytes()).as_ref(),
        ))
    }

    /// Resolves the language of an EDU verification mail: the actor's saved setting, then
    /// the request language, then English.
    async fn edu_mail_language(&self, user_id: &str, requested: Option<Language>) -> Language {
        let own = match self.user_settings(user_id).await {
            Ok(settings) => Language::written_in(settings.language.as_str()),
            Err(error) => {
                tracing::warn!(%error, "the language of an account's EDU mail could not be read");
                None
            }
        };
        Language::first_of([own, requested])
    }

    /// Starts EDU self-service verification for the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `email` if the address is not a qualifying academic domain,
    /// 403 `email_unverified` if the requester's own account email is not verified,
    /// 409 `secret_key_required` / `edu_not_eligible` / `edu_limit_reached` or conflict
    /// when mail is disabled, 429 when rate-limited, or 404 if the organization is gone.
    pub async fn request_edu_verification(
        &self,
        actor_user_id: &str,
        request: &RequestEduVerification,
        accept_language: Option<&str>,
    ) -> Result<(), AppError> {
        let requested_language = parse_edu_language(&request.language, accept_language);
        let email = AcademicEmail::parse(&request.email)
            .map_err(|error| AppError::bad_request(error).with_field("email"))?;
        if !self.settings().edu_domains().qualifies(email.domain()) {
            return Err(AppError::bad_request(
                "email address is not on an eligible academic domain",
            )
            .with_field("email"));
        }
        if !self.config().mail_enabled() {
            return Err(AppError::conflict(
                "outbound mail is not configured on this server",
            ));
        }
        let Some(org_id) = self.store().tenant().org_id() else {
            return Err(AppError::internal(
                "EDU verification outside an organization",
            ));
        };
        let digest_key = email.digest_key();
        let digest = self.edu_address_digest(&digest_key)?;
        let quota_key = format!("edu:{actor_user_id}");
        let Some(account_quota) = self.inner.mail.count_email_change(&quota_key) else {
            return Err(AppError::rate_limited(EDU_QUOTA_WAIT));
        };
        let Some(address_quota) = self.inner.mail.count_verification(&digest_key) else {
            self.inner
                .mail
                .give_back_email_change(&quota_key, account_quota);
            return Err(AppError::rate_limited(EDU_QUOTA_WAIT));
        };
        let language = self
            .edu_mail_language(actor_user_id, requested_language)
            .await;
        let payload = match Mailer::payload(&InLanguage {
            language: language.tag().to_owned(),
        }) {
            Ok(payload) => payload,
            Err(error) => {
                self.inner
                    .mail
                    .give_back_email_change(&quota_key, account_quota);
                self.inner
                    .mail
                    .give_back_verification(&digest_key, address_quota);
                return Err(error);
            }
        };
        let now = now_millis();
        let mail_id = new_id();
        let outcome = self
            .store()
            .request_edu_verification(EduVerificationRequest {
                org_id: &org_id,
                user_id: actor_user_id,
                address_digest: &digest,
                max_orgs: self.settings().edu_orgs_per_user(),
                now,
                mail: NewMail {
                    id: &mail_id,
                    kind: MailKind::EduVerification,
                    recipient: email.as_str(),
                    org_id: Some(&org_id),
                    user_id: Some(actor_user_id),
                    payload: &payload,
                    now,
                },
            })
            .await;
        match outcome {
            Ok(EduRequestOutcome::Queued) => {
                self.wake_mail();
                Ok(())
            }
            Ok(EduRequestOutcome::Refused(refusal)) => {
                self.inner
                    .mail
                    .give_back_email_change(&quota_key, account_quota);
                self.inner
                    .mail
                    .give_back_verification(&digest_key, address_quota);
                Err(edu_request_error(refusal))
            }
            Err(error) => {
                self.inner
                    .mail
                    .give_back_email_change(&quota_key, account_quota);
                self.inner
                    .mail
                    .give_back_verification(&digest_key, address_quota);
                Err(error.into())
            }
        }
    }

    /// Writes an EDU verification message when the mail drain claims it, minting a fresh
    /// single-use confirmation token stored only by its SHA-256 digest.
    pub(super) async fn write_edu_verification(
        &self,
        mail: &ClaimedMail,
        fence: &ServerFence,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<InLanguage>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let token = new_secret();
        let org_name = match self
            .store()
            .renew_edu_verification_link_for(fence, mail, &token_digest(&token), now_millis())
            .await?
        {
            MailRenewal::Renewed(name) => name,
            MailRenewal::Withdrawn => return Ok(Written::Withdrawn),
            MailRenewal::NotHeld => return Ok(Written::NotHeld),
        };
        let link = SecretLink::new(self.settings().server_url(), SecretPage::ConfirmEdu, &token);
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: edu_verification_content(&link, &org_name, fields.language()),
            },
            None,
        ))
    }

    /// Completes EDU self-service verification from the confirmation link's token.
    ///
    /// # Errors
    ///
    /// Returns 400 naming `token` if the token is missing, invalid, used, or expired;
    /// 409 `edu_not_eligible` or `edu_limit_reached` if the organization or cap changed;
    /// or 429 when rate-limited.
    pub async fn complete_edu_verification(
        &self,
        request: &CompleteEduVerification,
        address: Option<IpAddr>,
    ) -> Result<(), AppError> {
        let _attempt = self.admit_registration(address)?;
        let token = request.token.trim();
        if token.is_empty() {
            return Err(
                AppError::bad_request("a verification token is required").with_field("token")
            );
        }
        let digest = token_digest(token);
        match self
            .store()
            .complete_edu_verification(&digest, self.settings().edu_orgs_per_user(), now_millis())
            .await?
        {
            EduConfirmOutcome::Upgraded { org_id } => {
                self.forget_plans();
                super::paper_ingest::requeue_plan_limited(self, &org_id).await;
                Ok(())
            }
            EduConfirmOutcome::Invalid => Err(AppError::bad_request(
                "the academic verification link is invalid or has expired",
            )
            .with_field("token")),
            EduConfirmOutcome::NotEligible => Err(AppError::conflict(
                "only free shared organizations can self-verify for EDU",
            )
            .with_reason(Reason::EduNotEligible)),
            EduConfirmOutcome::CapReached => Err(AppError::conflict(
                "the active EDU organization limit has been reached",
            )
            .with_reason(Reason::EduLimitReached)),
        }
    }

    /// Checks `can_export_audit_log`, records `org_audit_exported` in `audit_log`, and
    /// returns the snapshot cutoff for streaming the organization's audit log.
    ///
    /// # Errors
    ///
    /// Returns 403 `plan_limit` (`can_export_audit_log`) if the plan disallows export.
    pub async fn begin_org_audit_export(
        &self,
        actor_user_id: &str,
    ) -> Result<AuditExportCursor, AppError> {
        Ok(self
            .store()
            .begin_org_audit_export(actor_user_id)
            .await?
            .into())
    }

    /// Reads the next bounded cursor page of organization audit records up to `cutoff`,
    /// re-verifying that `actor_user_id` still administers the organization and the plan
    /// still grants `can_export_audit_log`.
    ///
    /// # Errors
    ///
    /// Returns the store's error if authorization lapsed or the query fails.
    pub async fn org_audit_export_page(
        &self,
        actor_user_id: &str,
        cutoff: &AuditExportCursor,
        after: Option<&AuditExportCursor>,
        limit: i64,
    ) -> Result<Vec<AuditRecord>, AppError> {
        let store_cutoff: AuditExportCutoff = cutoff.into();
        let store_after: Option<AuditExportCutoff> = after.map(Into::into);
        Ok(self
            .store()
            .org_audit_export_page(actor_user_id, &store_cutoff, store_after.as_ref(), limit)
            .await?)
    }
}

fn parse_edu_language(explicit: &str, accept_language: Option<&str>) -> Option<Language> {
    Language::written_in(explicit).or_else(|| {
        accept_language.and_then(|hdr| {
            hdr.split(',').find_map(|item| {
                Language::written_in(item.split(';').next().unwrap_or_default().trim())
            })
        })
    })
}

fn edu_request_error(refusal: EduRequestRefusal) -> AppError {
    match refusal {
        EduRequestRefusal::AccountEmailUnverified => AppError::forbidden(
            "confirm your account email address before verifying an academic email",
        )
        .with_reason(Reason::EmailUnverified),
        EduRequestRefusal::NotEligible => {
            AppError::conflict("only free shared organizations can self-verify for EDU")
                .with_reason(Reason::EduNotEligible)
        }
        EduRequestRefusal::UserCapReached | EduRequestRefusal::AddressCapReached => {
            AppError::conflict("the active EDU organization limit has been reached")
                .with_reason(Reason::EduLimitReached)
        }
        EduRequestRefusal::NotFound => AppError::not_found("organization"),
    }
}

/// Builds the localized EDU verification email carrying the single-use confirmation link.
fn edu_verification_content(link: &SecretLink, org_name: &str, language: Language) -> Content {
    let label = if org_name.trim().is_empty() {
        "fvoci"
    } else {
        org_name.trim()
    };
    let (subject, intro, ending) = match language {
        Language::Korean => (
            "fvoci 교육(EDU) 플랜 인증",
            format!(
                "“{label}” 조직의 교육(EDU) 플랜 적용을 완료하려면 아래 링크를 열어 주세요. \
                 이 링크는 24시간 동안 한 번만 사용할 수 있습니다."
            ),
            "이 요청을 하지 않으셨다면 이 메일을 무시하셔도 됩니다.",
        ),
        Language::English => (
            "Verify your academic email for fvoci EDU",
            format!(
                "Open the link below to activate the EDU plan for “{label}”. \
                 This link works once and expires after 24 hours."
            ),
            "If you did not request EDU verification, you can ignore this email.",
        ),
    };
    Content::link(subject, &intro, ending, link.as_str(), language)
}

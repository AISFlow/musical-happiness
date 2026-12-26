//! Zero-external-script native in-app feedback submission and `/admin` management.
//!
//! Persists validated submissions directly into `feedback_submissions` (zero scraped
//! device/URL/UA PII) and, when `feedback_form_token` is configured, forwards a card into
//! fvoci's existing `board_forms` intake form backend.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fvoci_model::feedback::{
    FeedbackPage, FeedbackSubmissionRequest, FeedbackSubmitted, ValidatedFeedback,
};
use fvoci_model::{
    FormSubmission, OperatorAuditChannel, OperatorAuditOutcome, OperatorReasonRequest,
    operator_reason,
};
use fvoci_store::{NewOperatorAudit, RegisterQuery};
use serde_json::json;

use super::App;
use super::operator_compliance::{OperatorContext, OperatorRegisterQuery};
use crate::auth::now_millis;
use crate::error::AppError;

/// Maximum native feedback submissions per user within [`FEEDBACK_WINDOW`].
const MAX_USER_FEEDBACK: u32 = 10;

/// Sliding window for per-user feedback rate limiting (10 minutes).
const FEEDBACK_WINDOW: Duration = Duration::from_mins(10);

/// Maximum distinct users tracked in [`FeedbackLimiter`].
const MAX_TRACKED_FEEDBACK_USERS: usize = 50_000;

#[derive(Debug, Clone, Copy)]
struct FeedbackWindow {
    since: Instant,
    sent: u32,
}

#[derive(Debug, Default)]
struct FeedbackCounts {
    by_user: HashMap<String, FeedbackWindow>,
    order: VecDeque<String>,
}

/// Per-user rate limiter for `POST /api/v1/feedback`.
#[derive(Debug, Default)]
pub(super) struct FeedbackLimiter {
    counts: Mutex<FeedbackCounts>,
}

impl FeedbackLimiter {
    pub(super) fn take(&self, user_id: &str) -> Result<(), AppError> {
        let now = Instant::now();
        let mut guard = self.counts.lock().expect("feedback limiter poisoned");
        let FeedbackCounts { by_user, order } = &mut *guard;
        if let Some(entry) = by_user.get_mut(user_id) {
            let ends = entry.since + FEEDBACK_WINDOW;
            if ends <= now {
                *entry = FeedbackWindow {
                    since: now,
                    sent: 1,
                };
                return Ok(());
            }
            if entry.sent >= MAX_USER_FEEDBACK {
                return Err(AppError::rate_limited(ends - now));
            }
            entry.sent = entry.sent.saturating_add(1);
            return Ok(());
        }
        if by_user.len() >= MAX_TRACKED_FEEDBACK_USERS
            && let Some(oldest) = order.pop_front()
        {
            by_user.remove(&oldest);
        }
        by_user.insert(
            user_id.to_owned(),
            FeedbackWindow {
                since: now,
                sent: 1,
            },
        );
        order.push_back(user_id.to_owned());
        Ok(())
    }
}

impl App {
    /// Records one native in-app feedback submission (rate-limited by both user and IP,
    /// storing only what the user explicitly typed) and optionally forwards it into a
    /// configured `board_forms` intake form (`feedback_form_token`).
    ///
    /// # Errors
    ///
    /// Returns `429` when rate-limited, `400` naming invalid fields, or store errors.
    pub async fn submit_feedback(
        &self,
        user_id: &str,
        request: &FeedbackSubmissionRequest,
        address: Option<IpAddr>,
    ) -> Result<FeedbackSubmitted, AppError> {
        self.feedback_limiter().take(user_id)?;
        self.form_submissions().take(address)?;
        let valid = request.validate()?;
        let submitted = self
            .store()
            .create_feedback_submission(user_id, &valid, now_millis())
            .await?;
        let token = self.config().feedback_form_token.trim();
        if !token.is_empty() {
            self.forward_feedback_to_intake_form(token, &valid).await;
        }
        Ok(submitted)
    }

    /// Forwards feedback category, summary, and message into the configured intake board
    /// form (omitting `contact_email` PII so account erasure leaves zero lingering copies).
    /// The configured intake form should not require extra custom fields or consent gates.
    async fn forward_feedback_to_intake_form(&self, token: &str, feedback: &ValidatedFeedback) {
        let (app, form) = match self.enter_board_form(token).await {
            Ok(Some(found)) => found,
            Ok(None) => {
                tracing::warn!(
                    "configured native feedback intake form token matched no active form"
                );
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "failed to load native feedback intake form");
                return;
            }
        };
        let title = format!("[{}] {}", feedback.category.as_str(), feedback.summary);
        let submission = FormSubmission {
            title,
            note: feedback.message.clone(),
            values: fvoci_model::JsonMap::new(),
            consent_accepted: false,
            consent_digest: None,
        };
        if let Err(error) = app.submit_board_form(&form, token, &submission).await {
            tracing::warn!(%error, "native feedback intake form forwarding failed");
        }
    }

    /// Lists stored native feedback submissions for `/admin`.
    ///
    /// # Errors
    ///
    /// Returns store errors.
    pub async fn operator_list_feedback(
        &self,
        ctx: &OperatorContext<'_>,
        query: OperatorRegisterQuery<'_>,
    ) -> Result<FeedbackPage, AppError> {
        let page = self
            .store()
            .list_feedback_submissions(RegisterQuery {
                limit: query.limit,
                before: query.before,
            })
            .await?;
        let audit = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "list_feedback",
            subject_user_id: None,
            target_org_id: None,
            reason: "operator feedback review",
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({ "returned": page.entries.len() }).into(),
            created_at: now_millis(),
        };
        self.store().record_operator_audit(&audit).await?;
        Ok(page)
    }

    /// Deletes one stored feedback submission and records an audited operator action.
    ///
    /// # Errors
    ///
    /// Returns `400` if `reason` is invalid, `404` if not found, or store errors.
    pub async fn operator_delete_feedback(
        &self,
        ctx: &OperatorContext<'_>,
        feedback_id: &str,
        request: &OperatorReasonRequest,
    ) -> Result<(), AppError> {
        let reason = operator_reason(&request.reason)?;
        let audit = NewOperatorAudit {
            actor_user_id: Some(ctx.actor_user_id),
            actor_channel: OperatorAuditChannel::WebAdmin,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
            action: "delete_feedback",
            subject_user_id: None,
            target_org_id: None,
            reason: &reason,
            outcome: OperatorAuditOutcome::Succeeded,
            detail: json!({ "feedbackId": feedback_id }).into(),
            created_at: now_millis(),
        };
        if !self
            .store()
            .delete_feedback_submission(feedback_id, &audit)
            .await?
        {
            return Err(AppError::not_found("feedback"));
        }
        Ok(())
    }
}

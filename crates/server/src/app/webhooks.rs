//! The webhook endpoints of an organization, as its administrators register, change,
//! try and read them, through the handle of that organization ([`crate::api::org`]'s
//! `OrgAdmin`).
//!
//! A signing secret is made here, shown once in the answer that made it, and stored as
//! the server's key sealed it for the endpoint ([`secret_context`]): a server without
//! `secret_key` registers no endpoint. An address is checked here as it is registered,
//! and again by every post ([`crate::webhook::WebhookClient`]).
//!
//! An account's own space has no endpoint: what is in it is its owner's alone.

use fvoci_model::{
    IssuedWebhookEndpoint, NewWebhookEndpoint, Session, WebhookDelivery, WebhookEndpoint,
    WebhookEndpointPatch, WebhookEvent, WebhookEventType, WebhookPayload, WebhookTest, is_id,
    new_id,
};
use fvoci_store::{
    EndpointChange, EndpointChanged, EndpointDeleted, EndpointMade, NewEndpointRow,
    PasskeyStepUpFailure, Redelivery,
};

use super::App;
use super::list_page::ListPage;
use crate::error::{AppError, OrMissing, Reason};
use crate::webhook::{UrlRefusal, new_signing_secret, secret_context};

/// How many deliveries of an organization may be asked for again and not yet settled:
/// what an administrator asks again is posted as fairly as the rest, a few at a time.
const REDELIVERIES_AT_ONCE: i64 = 100;

/// How long one is told to wait who asked for more: a while for those asked to be posted.
const REDELIVERIES_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

impl App {
    /// The endpoints of the handle's organization, the oldest first.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn webhook_endpoints(&self) -> Result<Vec<WebhookEndpoint>, AppError> {
        Ok(self.store().webhook_endpoints().await?)
    }

    /// The endpoint `endpoint_id` of the handle's organization.
    ///
    /// # Errors
    ///
    /// Returns 404 if there is none, and the store's error.
    pub async fn webhook_endpoint(&self, endpoint_id: &str) -> Result<WebhookEndpoint, AppError> {
        self.store()
            .webhook_endpoint(endpoint_id)
            .await?
            .ok_or_else(|| AppError::not_found("webhook endpoint"))
    }

    /// Registers an endpoint of the organization `org_id`, the handle's, on behalf of
    /// its administrator `actor_id`, with a new signing secret, answered once.
    ///
    /// # Errors
    ///
    /// Returns 400 for an endpoint that is refused (the address with the reason
    /// `webhook_url_refused`), 404 for a workspace that is none of the organization's
    /// in use or an actor who administers it no more, 409 for an account's own space,
    /// for the organization's last endpoint taken (`webhook_limit`) and without the
    /// server's key to seal the secret with (`secret_key_required`), and the store's
    /// error.
    pub async fn create_webhook_endpoint(
        &self,
        org_id: &str,
        session: &Session,
        new: &NewWebhookEndpoint,
    ) -> Result<IssuedWebhookEndpoint, AppError> {
        new.validate()?;
        self.refuse_own_space().await?;
        if !self.entitlements().await?.can_use_org_webhooks {
            return Err(AppError::plan_limit(
                fvoci_model::Capability::CanUseOrgWebhooks,
            ));
        }
        let id = new_id();
        let secret = new_signing_secret();
        // Before the address is resolved: a server without its key asks nothing of DNS.
        let sealed = self.seal_signing_secret(org_id, &id, &secret)?;
        self.check_webhook_url(&new.url).await?;
        let row = NewEndpointRow {
            id: &id,
            workspace_id: new.workspace_id.as_deref(),
            url: &new.url,
            description: &new.description,
            events: &new.events,
            payload_format: new.payload_format,
            secret_sealed: &sealed,
        };
        match self
            .store()
            .create_webhook_endpoint_for_session(row, &session.user_id, &session.id)
            .await
            .or_missing("organization")?
        {
            EndpointMade::Made(endpoint) => Ok(IssuedWebhookEndpoint { endpoint, secret }),
            EndpointMade::TooMany => Err(AppError::conflict(
                "the organization has as many webhook endpoints as it may",
            )
            .with_reason(Reason::WebhookLimit)),
            EndpointMade::NoSuchWorkspace => Err(AppError::not_found("workspace")),
            EndpointMade::PasskeyStepUpRequired(failure) => Err(passkey_step_up_error(failure)),
        }
    }

    /// Changes the endpoint `endpoint_id` as `patch` says, on behalf of the
    /// administrator's `session`.
    ///
    /// # Errors
    ///
    /// Returns 400 for a change that is refused, 403 (`passkey_step_up_required` or
    /// `plan_limit`), 404 if there is no such endpoint or the actor administers the
    /// organization no more, and the store's error.
    pub async fn change_webhook_endpoint(
        &self,
        endpoint_id: &str,
        session: &Session,
        patch: &WebhookEndpointPatch,
    ) -> Result<WebhookEndpoint, AppError> {
        patch.validate()?;
        let endpoint = self.webhook_endpoint(endpoint_id).await?;
        if let Some(events) = &patch.events {
            // What an endpoint of a workspace may hear of, as it is registered.
            NewWebhookEndpoint {
                url: endpoint.url.clone(),
                description: String::new(),
                events: events.clone(),
                payload_format: patch.payload_format.unwrap_or(endpoint.payload_format),
                workspace_id: endpoint.workspace_id.clone(),
            }
            .validate()?;
        }
        let resulting_enabled = patch.enabled.unwrap_or(endpoint.enabled);
        let mutates_delivery = patch.url.as_deref().is_some_and(|url| url != endpoint.url)
            || patch.events.as_deref().is_some_and(|events| {
                canonical_events(events) != canonical_events(&endpoint.events)
            })
            || patch
                .payload_format
                .is_some_and(|format| format != endpoint.payload_format);
        if patch.enabled == Some(true) || (resulting_enabled && mutates_delivery) {
            let entitlements = self.entitlements().await?;
            if !entitlements.can_use_org_webhooks {
                return Err(AppError::plan_limit(
                    fvoci_model::Capability::CanUseOrgWebhooks,
                ));
            }
            if entitlements.max_org_webhooks == fvoci_model::Limit::AtMost(0) {
                return Err(AppError::plan_limit(
                    fvoci_model::Capability::MaxOrgWebhooks,
                ));
            }
        }
        if let Some(url) = &patch.url {
            self.check_webhook_url(url).await?;
        }
        let change = EndpointChange {
            url: patch.url.as_deref(),
            description: patch.description.as_deref(),
            events: patch.events.as_deref(),
            payload_format: patch.payload_format,
            enabled: patch.enabled,
            secret_sealed: None,
        };
        match self
            .store()
            .change_webhook_endpoint_for_session(endpoint_id, change, &session.user_id, &session.id)
            .await
            .or_missing("organization")?
        {
            EndpointChanged::Changed(endpoint) => Ok(endpoint),
            EndpointChanged::NotFound => Err(AppError::not_found("webhook endpoint")),
            EndpointChanged::PasskeyStepUpRequired(failure) => Err(passkey_step_up_error(failure)),
        }
    }

    /// Gives the endpoint `endpoint_id` a new signing secret, answered once, on behalf
    /// of the administrator's `session`. The one it replaces signs beside it for a day
    /// ([`PREVIOUS_SECRET_SIGNS_MILLIS`](fvoci_store::PREVIOUS_SECRET_SIGNS_MILLIS)),
    /// for the receiver to take the new one; the one before that signs nothing more.
    ///
    /// # Errors
    ///
    /// Returns 403 (`passkey_step_up_required`), 404 if there is no such endpoint or the
    /// actor administers the organization no more, 409 without the server's key
    /// (`secret_key_required`), and the store's error.
    pub async fn rotate_webhook_secret(
        &self,
        org_id: &str,
        endpoint_id: &str,
        session: &Session,
    ) -> Result<IssuedWebhookEndpoint, AppError> {
        // There first: what is not there is not there, with the server's key or without.
        self.webhook_endpoint(endpoint_id).await?;
        let secret = new_signing_secret();
        let sealed = self.seal_signing_secret(org_id, endpoint_id, &secret)?;
        let change = EndpointChange {
            secret_sealed: Some(&sealed),
            ..EndpointChange::default()
        };
        let endpoint = match self
            .store()
            .change_webhook_endpoint_for_session(endpoint_id, change, &session.user_id, &session.id)
            .await
            .or_missing("organization")?
        {
            EndpointChanged::Changed(endpoint) => endpoint,
            EndpointChanged::NotFound => return Err(AppError::not_found("webhook endpoint")),
            EndpointChanged::PasskeyStepUpRequired(failure) => {
                return Err(passkey_step_up_error(failure));
            }
        };
        Ok(IssuedWebhookEndpoint { endpoint, secret })
    }

    /// Deletes the endpoint `endpoint_id` and its log, on behalf of the administrator's
    /// `session`.
    ///
    /// # Errors
    ///
    /// Returns 403 (`passkey_step_up_required`), 404 if there is no such endpoint or the
    /// actor administers the organization no more, and the store's error.
    pub async fn delete_webhook_endpoint(
        &self,
        endpoint_id: &str,
        session: &Session,
    ) -> Result<(), AppError> {
        named(endpoint_id, "webhook endpoint")?;
        match self
            .store()
            .delete_webhook_endpoint_for_session(endpoint_id, &session.user_id, &session.id)
            .await
            .or_missing("organization")?
        {
            EndpointDeleted::Deleted => Ok(()),
            EndpointDeleted::NotFound => Err(AppError::not_found("webhook endpoint")),
            EndpointDeleted::PasskeyStepUpRequired(failure) => Err(passkey_step_up_error(failure)),
        }
    }

    /// Notes a test event for the endpoint `endpoint_id` of the organization `org_id`,
    /// due now, and answers it as it is posted. An endpoint has one test at most still
    /// to be posted: while one is, it is answered, and made due now unless its post is
    /// under way.
    ///
    /// # Errors
    ///
    /// Returns 404 if there is no such endpoint, or if `actor_id` administers the
    /// organization no more, 409 if it is turned off, and the store's error.
    pub async fn test_webhook_endpoint(
        &self,
        org_id: &str,
        endpoint_id: &str,
        actor_id: &str,
    ) -> Result<WebhookEvent, AppError> {
        let endpoint = self.webhook_endpoint(endpoint_id).await?;
        if !endpoint.enabled {
            return Err(AppError::conflict("the webhook endpoint is turned off"));
        }
        let Some(test) = self
            .store()
            .note_webhook_test(endpoint_id, &new_id(), actor_id)
            .await
            .or_missing("organization")?
        else {
            return Err(AppError::conflict("the webhook endpoint is turned off"));
        };
        Ok(WebhookEvent {
            id: test.event_id,
            created_at: test.created_at,
            organization_id: org_id.to_owned(),
            workspace_id: None,
            actor_id: None,
            payload: WebhookPayload::WebhookTest(WebhookTest {}),
        })
    }

    /// One page of the deliveries of the endpoint `endpoint_id`, the newest first.
    ///
    /// # Errors
    ///
    /// Returns 404 if there is no such endpoint, and the store's error.
    pub async fn webhook_deliveries(
        &self,
        endpoint_id: &str,
        asked: ListPage,
    ) -> Result<Vec<WebhookDelivery>, AppError> {
        self.webhook_endpoint(endpoint_id).await?;
        Ok(self
            .store()
            .webhook_deliveries(endpoint_id, asked.paging())
            .await?)
    }

    /// Makes the delivery of the event `event_id` to the endpoint `endpoint_id` due now,
    /// with every attempt again: no more than 100 of an organization's at once, asked
    /// for again and not yet settled.
    ///
    /// # Errors
    ///
    /// Returns 404 if there is no such delivery, or if `actor_id` administers the
    /// organization no more, 409 if the endpoint is turned off or
    /// the delivery is a test while another test of the endpoint is still to be posted
    /// (`webhook_test_pending`), 429 while the organization has as many asked for again
    /// as it may (`webhook_redeliveries_pending`), and the store's error.
    pub async fn redeliver_webhook(
        &self,
        endpoint_id: &str,
        event_id: &str,
        actor_id: &str,
    ) -> Result<(), AppError> {
        named(endpoint_id, "webhook delivery")?;
        named(event_id, "webhook delivery")?;
        match self
            .store()
            .redeliver_webhook(endpoint_id, event_id, REDELIVERIES_AT_ONCE, actor_id)
            .await
            .or_missing("organization")?
        {
            Redelivery::Queued => Ok(()),
            Redelivery::NotFound => Err(AppError::not_found("webhook delivery")),
            Redelivery::EndpointDisabled => {
                Err(AppError::conflict("the webhook endpoint is turned off"))
            }
            Redelivery::TooMany => Err(AppError::quota_reached(
                "the organization has as many webhook deliveries asked for again as it may",
                Reason::WebhookRedeliveriesPending,
                REDELIVERIES_WAIT,
            )),
            Redelivery::TestPending => Err(AppError::conflict(
                "another test of the webhook endpoint is still to be posted",
            )
            .with_reason(Reason::WebhookTestPending)),
        }
    }

    /// Refuses the handle's organization if it is an account's own space.
    async fn refuse_own_space(&self) -> Result<(), AppError> {
        if self.store().is_own_space().await? {
            return Err(AppError::conflict(
                "an account's own space has no webhooks: what is in it is its owner's alone",
            ));
        }
        Ok(())
    }

    /// Refuses an address that is not one to post to, saying why without repeating it.
    async fn check_webhook_url(&self, url: &str) -> Result<(), AppError> {
        self.inner
            .webhooks
            .check_registered(url)
            .await
            .map_err(|refusal: UrlRefusal| {
                AppError::bad_request(refusal)
                    .with_reason(Reason::WebhookUrlRefused)
                    .with_field("url")
            })
    }

    /// `secret` sealed for the endpoint `endpoint_id` of `org_id`.
    fn seal_signing_secret(
        &self,
        org_id: &str,
        endpoint_id: &str,
        secret: &str,
    ) -> Result<String, AppError> {
        let Some(key) = &self.config().secret_key else {
            return Err(AppError::conflict(
                "the server has no secret_key to seal the signing secret with",
            )
            .with_reason(Reason::SecretKeyRequired));
        };
        Ok(key.seal(secret, &secret_context(org_id, endpoint_id)))
    }
}

/// Canonical sorted, deduplicated event names for comparing against stored endpoints.
fn canonical_events(events: &[WebhookEventType]) -> Vec<&'static str> {
    let mut words: Vec<&'static str> = events.iter().map(|kind| kind.as_str()).collect();
    words.sort_unstable();
    words.dedup();
    words
}

/// Maps a transactional passkey step-up refusal to the HTTP 403 problem response.
fn passkey_step_up_error(failure: PasskeyStepUpFailure) -> AppError {
    let message = match failure {
        PasskeyStepUpFailure::Missing => {
            "step up with an active passkey: the organization requires passkeys"
        }
        PasskeyStepUpFailure::Cooldown => {
            "a passkey registered with a password cannot satisfy this organization's \
             passkey policy for 24 hours"
        }
    };
    AppError::forbidden(message).with_reason(Reason::PasskeyStepUpRequired)
}

/// Text that is no identifier names nothing: 404 `what`, as for an identifier of
/// nothing, before the store is asked to write by it.
fn named(id: &str, what: &str) -> Result<(), AppError> {
    if is_id(id) {
        Ok(())
    } else {
        Err(AppError::not_found(what))
    }
}

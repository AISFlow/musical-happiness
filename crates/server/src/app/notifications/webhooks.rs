//! The notifications that a webhook endpoint was turned off (`webhook_disabled`): of
//! the endpoint itself, read by whoever administers its organization, as the session
//! they ask with opens it. What its subject says is the endpoint as its block (titled
//! by its description, or the host of its address), and the organization as its
//! container; the kinds of these say nothing.

use std::collections::HashMap;

use fvoci_model::{ContainerKind, NotificationKind, SearchKind, Session, WebhookEndpoint};
use fvoci_store::{NotificationPlace, SessionTaken, StoredNotification};

use super::{Entry, Seen};
use crate::app::{App, sso};
use crate::error::AppError;

/// What a notification of `endpoint` calls it.
fn title_of(endpoint: &WebhookEndpoint) -> String {
    if !endpoint.description.trim().is_empty() {
        return endpoint.description.clone();
    }
    reqwest::Url::parse(&endpoint.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

impl App {
    /// Puts in `places` where each `webhook_disabled` notification of the organization
    /// `org_id` among `stored` is, for the user of `session` as it opens the
    /// organization.
    pub(super) async fn place_webhook_notifications<'stored>(
        &self,
        session: &Session,
        org_id: &str,
        stored: &'stored [StoredNotification],
        places: &mut HashMap<&'stored str, Seen>,
    ) -> Result<(), AppError> {
        let of_endpoints: Vec<&StoredNotification> = stored
            .iter()
            .filter(|told| told.org_id == org_id && told.kind == NotificationKind::WebhookDisabled)
            .collect();
        if of_endpoints.is_empty() {
            return Ok(());
        }
        let endpoint_ids: Vec<&str> = of_endpoints
            .iter()
            .map(|told| told.block_id.as_str())
            .collect();
        let entry = Entry::Session(session.into());
        let read = self
            .webhook_places_read_by(org_id, &session.user_id, entry, &endpoint_ids)
            .await?;
        for (told, place) in of_endpoints.into_iter().zip(read) {
            if let Some(place) = place {
                places.insert(told.id.as_str(), place);
            }
        }
        Ok(())
    }

    /// Where each endpoint among `endpoint_ids` of the organization `org_id` is, for
    /// `user_id` who administers it as `entry` lets them in; `None` for an endpoint
    /// that went, and for each of them for anybody else.
    pub(super) async fn webhook_places_read_by(
        &self,
        org_id: &str,
        user_id: &str,
        entry: Entry<'_>,
        endpoint_ids: &[&str],
    ) -> Result<Vec<Option<Seen>>, AppError> {
        let none = || endpoint_ids.iter().map(|_| None).collect();
        if !self
            .org_actor(user_id, org_id)
            .await?
            .administers_the_organization()
        {
            return Ok(none());
        }
        if let Entry::Session(asker) = entry {
            let required = self.store().required_provider_for(user_id, org_id).await?;
            let takes = SessionTaken::of_organization(required);
            if sso::require_session_opens(asker, org_id, &takes).is_err() {
                return Ok(none());
            }
        }
        let endpoints = self.in_organization(org_id)?.webhook_endpoints().await?;
        Ok(endpoint_ids
            .iter()
            .map(|endpoint_id| {
                let endpoint = endpoints
                    .iter()
                    .find(|endpoint| endpoint.id == *endpoint_id)?;
                Some(Seen {
                    place: NotificationPlace {
                        block_id: endpoint.id.clone(),
                        block_kind: SearchKind::Card,
                        title: title_of(endpoint),
                        container_id: org_id.to_owned(),
                        container_kind: ContainerKind::Board,
                        workspace_id: String::new(),
                    },
                    comment_id: String::new(),
                })
            })
            .collect())
    }
}

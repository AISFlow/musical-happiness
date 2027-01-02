//! The claim of the next message a sending that is free may take.

use std::sync::Arc;
use std::time::Duration;

use fvoci_model::MailLane;
use fvoci_store::{ClaimedMail, MailClaim, ServerFence};
use tokio::sync::OwnedSemaphorePermit;

use super::{Drain, Held, millis};
use crate::app::App;
use crate::auth::now_millis;
use crate::error::AppError;

/// How long a claim leases its message: longer than it waits for its turn and its
/// attempt.
const LEASE: Duration = Duration::from_hours(1);

/// Every lane, first first.
const LANES: [MailLane; 3] = [MailLane::Recovery, MailLane::Invitations, MailLane::Notices];

/// What one claim of [`App::claim_mail`] found.
pub(super) enum Claimed {
    /// A message to send, with what it holds while it is sent.
    Message(Box<(ClaimedMail, Held)>),
    /// Nothing due in `lanes`, passing over `passing`.
    Nothing {
        lanes: &'static [MailLane],
        passing: Vec<String>,
    },
}

impl App {
    /// Claims the next message `connection` may send: a recovery message only, unless
    /// one of the others' sendings is free; and passing over the organizations that
    /// send their share already, unless no other's message is due.
    pub(super) async fn claim_mail(
        &self,
        drain: &Arc<Drain>,
        fence: ServerFence,
        connection: OwnedSemaphorePermit,
    ) -> Result<Claimed, AppError> {
        let other = Arc::clone(&drain.others).try_acquire_owned().ok();
        let lanes: &'static [MailLane] = if other.is_some() { &LANES } else { &LANES[..1] };
        let (passing, crowded) = {
            let sending = drain.sending();
            let crowded: Vec<String> = sending
                .orgs
                .iter()
                .filter(|(_, count)| **count >= drain.per_org)
                .map(|(org, _)| org.clone())
                .collect();
            (sending.ids.iter().cloned().collect::<Vec<_>>(), crowded)
        };
        let now = now_millis();
        let mut claim = MailClaim {
            now,
            lease_until: now.saturating_add(millis(LEASE)),
            lanes,
            passing_orgs: &crowded,
            passing: &passing,
        };
        let mut claimed = self.store().claim_mail(&fence, &claim).await?;
        if claimed.is_none() && !crowded.is_empty() {
            claim.passing_orgs = &[];
            claimed = self.store().claim_mail(&fence, &claim).await?;
        }
        let Some(mail) = claimed else {
            return Ok(Claimed::Nothing { lanes, passing });
        };
        let mut sending = drain.sending();
        sending.ids.insert(mail.id.clone());
        if let Some(org) = &mail.org_id {
            *sending.orgs.entry(org.clone()).or_default() += 1;
        }
        drop(sending);
        let held = Held {
            drain: Arc::clone(drain),
            fence,
            id: Some(mail.id.clone()),
            org: mail.org_id.clone(),
            token: Some(self.inner.background.token()),
            _connection: connection,
            _other: other.filter(|_| mail.kind.lane() != MailLane::Recovery),
        };
        Ok(Claimed::Message(Box::new((mail, held))))
    }
}

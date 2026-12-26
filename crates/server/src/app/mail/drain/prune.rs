//! The pruning of the outbox (`mail_outbox`): every hour, by the drain, or by a loop of its
//! own where the server sends no mail.

use std::time::Duration;

use fvoci_model::MailOutcome;
use fvoci_store::ServerFence;
use tokio_util::sync::CancellationToken;

use super::millis;
use crate::app::App;
use crate::auth::now_millis;

/// How often the outbox is pruned of what its retention passed.
pub(super) const PRUNE_INTERVAL: Duration = Duration::from_hours(1);

/// How [`App::prune_mail_outbox`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PruneStop {
    /// Pruning finished (or logged a store error and left the rest for the next pass).
    Done,
    /// Shutdown stopped the drain.
    Stopped,
    /// The server's advisory lock was lost.
    LockLost,
}

impl App {
    /// Prunes expired `mail_outbox` rows periodically while outbound mail sending is
    /// disabled, under the server lock `fence` proves, until `stop` or lock loss.
    pub(in crate::app) async fn prune_mail_loop(
        &self,
        fence: ServerFence,
        stop: CancellationToken,
    ) {
        let work = self.prune_mail_every_hour(fence, stop);
        self.inner.mail.forgetting_passed_hours(work).await;
    }

    async fn prune_mail_every_hour(&self, fence: ServerFence, stop: CancellationToken) {
        let retention = self.inner.mail.drain.retention;
        let lost = self.server_lock_lost();
        tokio::pin!(lost);
        loop {
            match self
                .prune_mail_outbox(&fence, retention, &stop, lost.as_mut())
                .await
            {
                PruneStop::Done => {}
                PruneStop::Stopped | PruneStop::LockLost => return,
            }
            tokio::select! {
                () = stop.cancelled() => return,
                () = &mut lost => return,
                () = tokio::time::sleep(PRUNE_INTERVAL) => {}
            }
        }
    }

    /// Removes the messages whose outcome is older than `retention`, and gives up those
    /// that waited as long without one, one batch at a time under `fence`; stops before
    /// or between batches if `stop` or `lost` fires. What fails is logged and left for
    /// the next pass.
    pub(super) async fn prune_mail_outbox(
        &self,
        fence: &ServerFence,
        retention: Duration,
        stop: &CancellationToken,
        mut lost: std::pin::Pin<&mut (impl Future<Output = ()> + Send)>,
    ) -> PruneStop {
        let now = now_millis();
        let before = now.saturating_sub(millis(retention));
        let mut removed = 0_u64;
        let mut given_up = 0_u64;
        let ended = loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break PruneStop::Stopped,
                () = lost.as_mut() => break PruneStop::LockLost,
                () = std::future::ready(()) => {}
            }
            match self
                .store()
                .prune_mail_outbox_batch(fence, before, now)
                .await
            {
                Ok(batch) => {
                    removed += batch.removed;
                    for (kind, count) in batch.given_up {
                        given_up += count;
                        self.metrics().mail_outcomes(
                            kind.as_str(),
                            MailOutcome::GivenUp.as_str(),
                            count,
                        );
                    }
                    if !batch.more {
                        break PruneStop::Done;
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "the outbox could not be pruned");
                    break PruneStop::Done;
                }
            }
        };
        if removed > 0 || given_up > 0 {
            tracing::info!(removed, given_up, "the outbox was pruned");
        }
        ended
    }
}

//! The mail the server sends by itself: the drain of the outbox, and on a schedule the
//! reminders of due dates and the yearly privacy notice, started and stopped together.

use tokio_util::sync::CancellationToken;

use super::App;
use super::{board_templates_sweep, due_automations, due_reminders, privacy_notice};
use crate::scheduler::RecurringTask;

/// The server's scheduled mail and deadline upkeep jobs, each `None` where it does not run.
pub(crate) struct MailUpkeep {
    drain: Option<(CancellationToken, tokio::task::JoinHandle<()>)>,
    due_reminders: Option<RecurringTask>,
    due_automations: Option<RecurringTask>,
    card_template_sweep: Option<RecurringTask>,
    privacy_notices: Option<RecurringTask>,
}

impl MailUpkeep {
    /// Stops the jobs, waiting for a run under way to end. The messages the drain is
    /// sending are background work, which the shutdown waits for; those waiting for
    /// their turn are let go of, and sent when the server starts again. A drain whose
    /// lock was lost stopped already (`App::drain_mail`).
    pub(crate) async fn cancel(self) {
        if let Some((stop, drain)) = self.drain {
            stop.cancel();
            if let Err(error) = drain.await {
                tracing::error!(%error, "the drain of the outbox ended badly");
            }
        }
        for task in [
            self.due_reminders,
            self.due_automations,
            self.card_template_sweep,
            self.privacy_notices,
        ]
        .into_iter()
        .flatten()
        {
            task.cancel().await;
        }
    }
}

/// Starts the scheduled mail and deadline jobs the configuration asks for: on the server
/// holding the lock, runs the full outbox drain when outbound mail is enabled, or periodic
/// outbox retention pruning alone when mail is disabled so historical rows are still purged.
pub(crate) fn start(app: &App) -> MailUpkeep {
    let drain = app.server_fence().map(|fence| {
        let stop = CancellationToken::new();
        let app = app.clone();
        let stopping = stop.clone();
        let enabled = app.inner.mail.is_enabled();
        (
            stop,
            tokio::spawn(crate::scheduler::scope_background_upkeep(async move {
                if enabled {
                    app.drain_mail(fence, stopping).await;
                } else {
                    app.prune_mail_loop(fence, stopping).await;
                }
            })),
        )
    });
    MailUpkeep {
        drain,
        due_reminders: due_reminders::start_upkeep(app),
        due_automations: due_automations::start_upkeep(app),
        card_template_sweep: board_templates_sweep::start_upkeep(app),
        privacy_notices: privacy_notice::start_upkeep(app),
    }
}

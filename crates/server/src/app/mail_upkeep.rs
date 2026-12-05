//! The mail the server sends by itself: the drain of the outbox, and on a schedule the
//! reminders of due dates and the yearly privacy notice, started and stopped together.

use tokio_util::sync::CancellationToken;

use super::App;
use super::{due_reminders, privacy_notice};
use crate::scheduler::RecurringTask;

/// The server's mail jobs, each `None` where it does not run.
pub(crate) struct MailUpkeep {
    drain: Option<(CancellationToken, tokio::task::JoinHandle<()>)>,
    due_reminders: Option<RecurringTask>,
    privacy_notices: Option<RecurringTask>,
}

impl MailUpkeep {
    /// Stops the jobs, waiting for a run under way to end. The messages the drain is
    /// sending are background work, which the shutdown waits for; those waiting for
    /// their turn are let go of, and sent when the server starts again.
    pub(crate) async fn cancel(self) {
        if let Some((stop, drain)) = self.drain {
            stop.cancel();
            if let Err(error) = drain.await {
                tracing::error!(%error, "the drain of the outbox ended badly");
            }
        }
        for task in [self.due_reminders, self.privacy_notices]
            .into_iter()
            .flatten()
        {
            task.cancel().await;
        }
    }
}

/// Starts the mail jobs the configuration asks for: the drain wherever mail is sent by
/// the server that holds the lock.
pub(crate) fn start(app: &App) -> MailUpkeep {
    let drain = (app.inner.mail.is_enabled() && app.holds_server_lock()).then(|| {
        let stop = CancellationToken::new();
        let app = app.clone();
        let stopping = stop.clone();
        (
            stop,
            tokio::spawn(async move { app.drain_mail(stopping).await }),
        )
    });
    MailUpkeep {
        drain,
        due_reminders: due_reminders::start_upkeep(app),
        privacy_notices: privacy_notice::start_upkeep(app),
    }
}

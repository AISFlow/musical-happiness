//! Work that repeats at a fixed interval until it is cancelled.

use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tokio_util::sync::{CancellationToken, DropGuard};

/// Which server execution scope the current Tokio task belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskScope {
    HttpRequest,
    BackgroundUpkeep,
}

tokio::task_local! {
    static TASK_SCOPE: TaskScope;
}

/// Runs `future` inside the HTTP request task scope so [`in_http_request`] returns `true`
/// across `.await` points on this task.
pub(crate) async fn scope_http_request<F: Future>(future: F) -> F::Output {
    TASK_SCOPE.scope(TaskScope::HttpRequest, future).await
}

/// Runs `future` inside the background upkeep task scope so [`in_background_upkeep`]
/// returns `true` across `.await` points on this task.
pub(crate) async fn scope_background_upkeep<F: Future>(future: F) -> F::Output {
    TASK_SCOPE.scope(TaskScope::BackgroundUpkeep, future).await
}

/// Captures the caller's current [`TaskScope`] synchronously and returns a future that runs
/// `future` inside that same scope (if any) when polled on another task.
pub(crate) fn inherit_scope<F>(future: F) -> impl Future<Output = F::Output> + Send + 'static
where
    F: Future + Send + 'static,
{
    let scope = TASK_SCOPE.try_with(|scope| *scope).ok();
    async move {
        match scope {
            Some(scope) => TASK_SCOPE.scope(scope, future).await,
            None => future.await,
        }
    }
}

/// Spawns `future` on Tokio inside the background upkeep task scope.
pub(crate) fn spawn_background_upkeep<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(scope_background_upkeep(future))
}

/// Spawns `future` on Tokio, inheriting the caller's current [`TaskScope`] if one is active.
pub(crate) fn spawn_inheriting_scope<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    tokio::spawn(inherit_scope(future))
}

/// Whether the current Tokio task is running inside an HTTP request scope.
#[must_use]
pub fn in_http_request() -> bool {
    matches!(
        TASK_SCOPE.try_with(|scope| *scope),
        Ok(TaskScope::HttpRequest)
    )
}

/// Whether the current Tokio task is running inside a background upkeep scope.
#[must_use]
pub fn in_background_upkeep() -> bool {
    matches!(
        TASK_SCOPE.try_with(|scope| *scope),
        Ok(TaskScope::BackgroundUpkeep)
    )
}

/// A piece of work that runs again and again, one interval apart, in a task of its own.
///
/// Dropping the handle stops the task after the run that is under way;
/// [`RecurringTask::cancel`] also waits for that.
#[derive(Debug)]
pub struct RecurringTask {
    name: &'static str,
    interval: Duration,
    /// Cancels the task when the handle goes away.
    stop: DropGuard,
    running: JoinHandle<()>,
}

impl RecurringTask {
    /// Starts running `work` every `interval`, for the first time one interval from now.
    ///
    /// A run that takes longer than the interval makes the task skip the runs it missed
    /// rather than catch up with them.
    ///
    /// # Panics
    ///
    /// Panics if `interval` is zero, or if called outside a Tokio runtime.
    pub fn spawn<Work, Run>(name: &'static str, interval: Duration, work: Work) -> Self
    where
        Work: FnMut() -> Run + Send + 'static,
        Run: Future<Output = ()> + Send,
    {
        Self::spawn_from(name, interval, Instant::now() + interval, work)
    }

    /// Starts running `work` every `interval`, for the first time right away: for
    /// housekeeping that a server which is restarted more often than the interval would
    /// otherwise never get to.
    ///
    /// # Panics
    ///
    /// Panics if `interval` is zero, or if called outside a Tokio runtime.
    pub fn spawn_starting_now<Work, Run>(name: &'static str, interval: Duration, work: Work) -> Self
    where
        Work: FnMut() -> Run + Send + 'static,
        Run: Future<Output = ()> + Send,
    {
        Self::spawn_from(name, interval, Instant::now(), work)
    }

    fn spawn_from<Work, Run>(
        name: &'static str,
        interval: Duration,
        first: Instant,
        mut work: Work,
    ) -> Self
    where
        Work: FnMut() -> Run + Send + 'static,
        Run: Future<Output = ()> + Send,
    {
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let running = tokio::spawn(async move {
            let mut ticker = interval_at(first, interval);
            ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    biased;
                    () = stopped.cancelled() => return,
                    _ = ticker.tick() => scope_background_upkeep(work()).await,
                }
            }
        });
        Self {
            name,
            interval,
            stop: stop.drop_guard(),
            running,
        }
    }

    /// The name the task was given.
    pub fn name(&self) -> &str {
        self.name
    }

    /// The time between two runs.
    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Stops the task and waits until it has stopped. A run that is under way finishes
    /// first; no further run starts.
    pub async fn cancel(self) {
        let Self {
            name,
            stop,
            running,
            ..
        } = self;
        drop(stop);
        if let Err(error) = running.await {
            tracing::error!(task = name, %error, "a recurring task ended abnormally");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use tokio::time::sleep;

    use super::*;

    /// A task that counts its runs.
    fn counting_task(name: &'static str, interval: Duration) -> (RecurringTask, Arc<AtomicU32>) {
        let count = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&count);
        let task = RecurringTask::spawn(name, interval, move || {
            let counted = Arc::clone(&counted);
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        (task, count)
    }

    /// A recurring task runs at each interval and stops running once cancelled.
    #[tokio::test(start_paused = true)]
    async fn create_recurring_task() {
        let interval = Duration::from_millis(500);
        let (task, count) = counting_task("Test Recurring Task", interval);
        assert_eq!(
            count.load(Ordering::SeqCst),
            0,
            "no run before the interval"
        );

        sleep(interval + Duration::from_millis(200)).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "one run after one interval"
        );

        sleep(interval).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            2,
            "two runs after two intervals"
        );
        assert_eq!(task.name(), "Test Recurring Task");
        assert_eq!(task.interval(), interval);

        task.cancel().await;
        sleep(interval * 10).await;
        assert_eq!(count.load(Ordering::SeqCst), 2, "no run after cancelling");
    }

    /// A recurring task cancelled before its first run never runs.
    #[tokio::test(start_paused = true)]
    async fn cancel_task() {
        let interval = Duration::from_millis(100);
        let (task, count) = counting_task("Test Task", interval);
        assert_eq!(
            count.load(Ordering::SeqCst),
            0,
            "no run before the interval"
        );

        task.cancel().await;

        sleep(interval * 2).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            0,
            "a cancelled task never runs"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_the_handle_stops_the_task() {
        let interval = Duration::from_millis(100);
        let (task, count) = counting_task("Dropped Task", interval);
        sleep(interval + Duration::from_millis(50)).await;
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "one run after one interval"
        );

        drop(task);

        sleep(interval * 10).await;
        assert_eq!(count.load(Ordering::SeqCst), 1, "no run after the drop");
    }

    /// Cancelling waits for the run that is under way instead of cutting it short.
    #[tokio::test(start_paused = true)]
    async fn cancel_lets_the_current_run_finish() {
        let interval = Duration::from_millis(100);
        let finished = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&finished);
        let task = RecurringTask::spawn("Slow Task", interval, move || {
            let counted = Arc::clone(&counted);
            async move {
                sleep(Duration::from_millis(250)).await;
                counted.fetch_add(1, Ordering::SeqCst);
            }
        });
        // The first run starts at 100 ms and is in its sleep at 150 ms.
        sleep(Duration::from_millis(150)).await;
        assert_eq!(finished.load(Ordering::SeqCst), 0, "the run is under way");

        task.cancel().await;

        assert_eq!(finished.load(Ordering::SeqCst), 1, "the run finished");
    }

    /// Task-local scopes stay `true` across `.await` points on the scoped task and stay
    /// `false` by default and on sibling spawned tasks.
    #[tokio::test]
    async fn task_scopes_track_await_points_and_isolate_sibling_tasks() {
        assert!(!in_http_request(), "default outside HTTP scope");
        assert!(!in_background_upkeep(), "default outside upkeep scope");

        scope_http_request(async {
            assert!(in_http_request(), "inside HTTP scope before await");
            assert!(!in_background_upkeep(), "HTTP scope is not upkeep");
            tokio::task::yield_now().await;
            assert!(in_http_request(), "inside HTTP scope after await");
            let sibling = tokio::spawn(async { (in_http_request(), in_background_upkeep()) })
                .await
                .expect("sibling joins");
            assert_eq!(
                sibling,
                (false, false),
                "sibling does not inherit HTTP scope"
            );
        })
        .await;

        assert!(!in_http_request(), "cleared after HTTP scope");

        scope_background_upkeep(async {
            assert!(in_background_upkeep(), "inside upkeep scope before await");
            assert!(!in_http_request(), "upkeep scope is not HTTP");
            tokio::task::yield_now().await;
            assert!(in_background_upkeep(), "inside upkeep scope after await");
            let sibling = tokio::spawn(async { (in_http_request(), in_background_upkeep()) })
                .await
                .expect("sibling joins");
            assert_eq!(
                sibling,
                (false, false),
                "sibling does not inherit upkeep scope"
            );
        })
        .await;

        assert!(!in_background_upkeep(), "cleared after upkeep scope");
    }

    /// Recurring tasks run each tick inside the background upkeep task scope.
    #[tokio::test(start_paused = true)]
    async fn recurring_task_runs_inside_background_upkeep_scope() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let tx = Arc::new(std::sync::Mutex::new(Some(tx)));
        let task =
            RecurringTask::spawn_starting_now("Scoped Task", Duration::from_secs(1), move || {
                let tx = Arc::clone(&tx);
                async move {
                    let before = (in_http_request(), in_background_upkeep());
                    tokio::task::yield_now().await;
                    let after = (in_http_request(), in_background_upkeep());
                    if let Some(tx) = tx.lock().expect("oneshot lock").take() {
                        let _ = tx.send((before, after));
                    }
                }
            });
        let (before, after) = rx.await.expect("scoped tick observed");
        assert_eq!(before, (false, true), "upkeep scope set before await");
        assert_eq!(after, (false, true), "upkeep scope kept after await");
        task.cancel().await;
    }

    /// `spawn_background_upkeep` always enters the upkeep scope even when launched from an
    /// unscoped or HTTP-scoped task, and nested scopes switch without allowing both flags.
    #[tokio::test]
    async fn spawn_background_upkeep_and_nested_scope_switching() {
        let from_unscoped = spawn_background_upkeep(async {
            let before = (in_http_request(), in_background_upkeep());
            tokio::task::yield_now().await;
            let after = (in_http_request(), in_background_upkeep());
            (before, after)
        })
        .await
        .expect("upkeep task joins");
        assert_eq!(
            from_unscoped,
            ((false, true), (false, true)),
            "unscoped caller spawns upkeep task"
        );

        scope_http_request(async {
            assert_eq!((in_http_request(), in_background_upkeep()), (true, false));
            scope_background_upkeep(async {
                assert_eq!(
                    (in_http_request(), in_background_upkeep()),
                    (false, true),
                    "nested upkeep replaces HTTP scope"
                );
                scope_http_request(async {
                    assert_eq!(
                        (in_http_request(), in_background_upkeep()),
                        (true, false),
                        "nested HTTP replaces upkeep scope"
                    );
                })
                .await;
                assert_eq!(
                    (in_http_request(), in_background_upkeep()),
                    (false, true),
                    "outer upkeep scope restored"
                );
            })
            .await;
            assert_eq!(
                (in_http_request(), in_background_upkeep()),
                (true, false),
                "outer HTTP scope restored"
            );

            let from_http = spawn_background_upkeep(async {
                let before = (in_http_request(), in_background_upkeep());
                tokio::task::yield_now().await;
                let after = (in_http_request(), in_background_upkeep());
                (before, after)
            })
            .await
            .expect("upkeep task from HTTP joins");
            assert_eq!(
                from_http,
                ((false, true), (false, true)),
                "HTTP caller spawning upkeep sees only upkeep scope"
            );
        })
        .await;
    }

    /// `spawn_inheriting_scope` preserves the caller's HTTP scope, upkeep scope, or
    /// absence of scope across the spawned task boundary and its `.await` points.
    #[tokio::test]
    async fn spawn_inheriting_scope_propagates_caller_scope() {
        let unscoped = spawn_inheriting_scope(async {
            let before = (in_http_request(), in_background_upkeep());
            tokio::task::yield_now().await;
            let after = (in_http_request(), in_background_upkeep());
            (before, after)
        })
        .await
        .expect("unscoped child joins");
        assert_eq!(
            unscoped,
            ((false, false), (false, false)),
            "unscoped caller inherits no scope"
        );

        let http_child = scope_http_request(async {
            spawn_inheriting_scope(async {
                let before = (in_http_request(), in_background_upkeep());
                tokio::task::yield_now().await;
                let after = (in_http_request(), in_background_upkeep());
                (before, after)
            })
            .await
            .expect("HTTP child joins")
        })
        .await;
        assert_eq!(
            http_child,
            ((true, false), (true, false)),
            "HTTP caller propagates HTTP scope"
        );

        let upkeep_child = scope_background_upkeep(async {
            spawn_inheriting_scope(async {
                let before = (in_http_request(), in_background_upkeep());
                tokio::task::yield_now().await;
                let after = (in_http_request(), in_background_upkeep());
                (before, after)
            })
            .await
            .expect("upkeep child joins")
        })
        .await;
        assert_eq!(
            upkeep_child,
            ((false, true), (false, true)),
            "upkeep caller propagates upkeep scope"
        );
    }
}

//! The task that holds the process of a worker: it starts the process, sends it one
//! request at a time, buries it when it dies and starts it again after a wait.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

use crate::collab_worker::frame::{HEADER_BYTES, header, length_of};
use crate::collab_worker::wire::{Answer, Request, Response, decode_response};
use crate::metrics::{Metrics, WorkerExit, WorkerStart};

#[cfg(feature = "test-util")]
use super::Ended;
use super::{
    Blame, CallError, Death, END_WAIT, FIRST_RESTART_WAIT, Job, LOG_TARGET, LONGEST_RESTART_WAIT,
    WorkerCommand, WorkerSettings,
};

/// What the task of a worker knows.
#[derive(Debug)]
struct State {
    settings: Arc<WorkerSettings>,
    /// The worker is to end now ([`Worker::end_now`]).
    ///
    /// [`Worker::end_now`]: super::Worker::end_now
    stopped: CancellationToken,
    metrics: Metrics,
    running: Option<Running>,
    /// The generation of the running worker, or of the next one if none runs.
    generation: u64,
    /// The deaths since the last answer.
    deaths: u32,
    /// When the next worker may be started.
    next_start: Instant,
}

#[derive(Debug)]
struct Running {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

/// The task of a worker: takes the jobs in turn until every handle is dropped, and
/// reaps a worker that dies between them.
pub(super) async fn hold(
    settings: Arc<WorkerSettings>,
    mut jobs: mpsc::Receiver<Job>,
    stopped: CancellationToken,
    metrics: Metrics,
) {
    let mut state = State {
        settings,
        stopped,
        metrics,
        running: None,
        generation: 0,
        deaths: 0,
        next_start: Instant::now(),
    };
    loop {
        let job = match state.running.as_mut() {
            // A worker that ended is buried before the next job is asked of it.
            Some(running) => tokio::select! {
                biased;
                status = running.child.wait() => {
                    let death = Death::Broken(format!("it ended by itself: {status:?}"));
                    state.bury(&death, Blame::Worker, WorkerExit::Died).await;
                    continue;
                }
                job = jobs.recv() => job,
            },
            None => jobs.recv().await,
        };
        let Some(job) = job else { break };
        match job {
            Job::Call {
                generation,
                frame,
                blame,
                #[cfg(feature = "test-util")]
                stop,
                answer,
            } => {
                let answered = state
                    .call(
                        generation,
                        &frame,
                        blame,
                        #[cfg(feature = "test-util")]
                        stop,
                    )
                    .await;
                let _ = answer.send(answered);
            }
            Job::Pid(answer) => {
                let pid = state
                    .running
                    .as_ref()
                    .and_then(|running| running.child.id());
                let _ = answer.send(pid);
            }
            #[cfg(feature = "test-util")]
            Job::Ended(answer) => {
                let _ = answer.send(Ended {
                    workers: state.generation,
                    in_a_row: state.deaths,
                });
            }
            Job::End(answer) => {
                state.end().await;
                let _ = answer.send(());
            }
        }
    }
    state.end().await;
}

impl State {
    async fn call(
        &mut self,
        generation: Option<u64>,
        frame: &[u8],
        blame: Blame,
        #[cfg(feature = "test-util")] stop: Option<Duration>,
    ) -> Result<(u64, Answer), CallError> {
        // A worker that ended while the job waited took its documents with it: the
        // request is not sent to it, and is not counted against them.
        if let Some(running) = self.running.as_mut()
            && let Ok(Some(status)) = running.child.try_wait()
        {
            let death = Death::Broken(format!("it ended by itself: {status:?}"));
            self.bury(&death, Blame::Worker, WorkerExit::Died).await;
        }
        if generation.is_some_and(|generation| generation != self.generation) {
            return Err(CallError::Lost);
        }
        if self.stopped.is_cancelled() {
            return Err(CallError::Unavailable("the worker was ended".to_owned()));
        }
        let generation = self.generation;
        if self.running.is_none() {
            self.running = Some(self.start().await?);
        }
        let limit = self.settings.limits.frame_bytes();
        let running = self.running.as_mut().expect("a worker runs");
        #[cfg(feature = "test-util")]
        let pid = running.child.id();
        let exchange = running.exchange(frame, limit);
        #[cfg(feature = "test-util")]
        let exchange = stopped_over(pid, stop, exchange);
        let (death, exit) = tokio::select! {
            answered = timeout(self.settings.timeout, exchange) => match answered {
                Ok(Ok(response)) => {
                    self.deaths = 0;
                    return response
                        .map(|answer| (generation, answer))
                        .map_err(CallError::Refused);
                }
                Ok(Err(broken)) => (Death::Broken(broken), WorkerExit::Died),
                Err(_) => (Death::TimedOut, WorkerExit::TimedOut),
            },
            () = self.stopped.cancelled() => (
                Death::Broken("the worker was ended under it".to_owned()),
                WorkerExit::Stopped,
            ),
        };
        self.bury(&death, blame, exit).await;
        Err(CallError::Died(death))
    }

    /// Starts a worker and gives it its limits, after the wait that the deaths before
    /// it call for.
    async fn start(&mut self) -> Result<Running, CallError> {
        let ended = || CallError::Unavailable("the worker was ended".to_owned());
        tokio::select! {
            () = sleep_until(self.next_start) => {}
            () = self.stopped.cancelled() => return Err(ended()),
        }
        let started = spawn(&self.settings).map_err(|error| error.to_string());
        let mut running = match started {
            Ok(running) => running,
            Err(error) => {
                self.count_death();
                self.metrics.collab_worker_started(WorkerStart::Failed);
                tracing::error!(target: LOG_TARGET, %error, "cannot start a collab worker");
                return Err(CallError::Unavailable(error));
            }
        };
        let configure = Request::Configure(self.settings.limits).encode();
        let limit = self.settings.limits.frame_bytes();
        let configured = tokio::select! {
            configured = timeout(self.settings.timeout, running.exchange(&configure, limit)) => configured,
            () = self.stopped.cancelled() => Ok(Err("the worker was ended".to_owned())),
        };
        match configured {
            Ok(Ok(Ok(Answer::Done))) => {
                self.metrics.collab_worker_started(WorkerStart::Ok);
                tracing::info!(target: LOG_TARGET, pid = running.child.id(), "started a collab worker");
                Ok(running)
            }
            other => {
                let _ = running.child.kill().await;
                self.count_death();
                self.metrics.collab_worker_started(WorkerStart::Failed);
                let error = format!("the worker did not take its limits: {other:?}");
                tracing::error!(target: LOG_TARGET, %error, "cannot start a collab worker");
                Err(CallError::Unavailable(error))
            }
        }
    }

    /// Kills the running worker and waits for its end, so that it leaves no zombie;
    /// what it held is gone with it. A death put down to the worker makes the next one
    /// wait ([`restart_wait`]).
    async fn bury(&mut self, death: &Death, blame: Blame, exit: WorkerExit) {
        self.generation += 1;
        if blame == Blame::Worker {
            self.count_death();
        }
        if let Some(mut running) = self.running.take() {
            let _ = running.child.start_kill();
            let status = running.child.wait().await;
            self.metrics.collab_worker_exited(exit);
            tracing::warn!(target: LOG_TARGET, %death, ?status, ?blame, "a collab worker died; the next request starts another");
        }
    }

    /// Ends the running worker: closes its input and kills it if it does not end in
    /// time.
    async fn end(&mut self) {
        if let Some(mut running) = self.running.take() {
            self.generation += 1;
            drop(running.input);
            if timeout(END_WAIT, running.child.wait()).await.is_err() {
                let _ = running.child.kill().await;
            }
            self.metrics.collab_worker_exited(WorkerExit::Stopped);
        }
    }

    fn count_death(&mut self) {
        self.deaths = self.deaths.saturating_add(1);
        self.next_start = Instant::now() + restart_wait(self.deaths);
    }
}

/// Runs `exchange` with the process `pid` stopped for `stop` first, if there is a stop:
/// the process goes on when it is up, unless the time limit drops `exchange` before
/// then, and the process is killed stopped.
#[cfg(feature = "test-util")]
async fn stopped_over<T>(
    pid: Option<u32>,
    stop: Option<Duration>,
    exchange: impl Future<Output = T>,
) -> T {
    let (Some(pid), Some(stop)) = (pid, stop) else {
        return exchange.await;
    };
    #[cfg(unix)]
    super::super::child::signal(pid, super::super::child::Signal::Stop);
    #[cfg(not(unix))]
    let _ = pid;
    let mut exchange = std::pin::pin!(exchange);
    tokio::select! {
        exchanged = &mut exchange => return exchanged,
        () = tokio::time::sleep(stop) => {}
    }
    #[cfg(unix)]
    super::super::child::signal(pid, super::super::child::Signal::Continue);
    exchange.await
}

fn spawn(settings: &WorkerSettings) -> std::io::Result<Running> {
    let WorkerCommand { program, args } = &settings.command;
    let mut command = Command::new(program);
    command
        .args(args)
        // The worker needs nothing from the environment, which may hold the
        // database's password.
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true);
    #[cfg(unix)]
    super::super::child::limit(&mut command, settings.memory_bytes);
    let mut child = command.spawn()?;
    let input = child.stdin.take().ok_or_else(no_pipe)?;
    let output = child.stdout.take().ok_or_else(no_pipe)?;
    Ok(Running {
        child,
        input,
        output: BufReader::new(output),
    })
}

fn no_pipe() -> std::io::Error {
    std::io::Error::other("the worker's pipe was not made")
}

/// The wait before a worker is started after `deaths` deaths in a row: none after the
/// first, then [`FIRST_RESTART_WAIT`], doubling up to [`LONGEST_RESTART_WAIT`].
fn restart_wait(deaths: u32) -> Duration {
    if deaths <= 1 {
        return Duration::ZERO;
    }
    let doublings = deaths.saturating_sub(2).min(16);
    FIRST_RESTART_WAIT
        .saturating_mul(1 << doublings)
        .min(LONGEST_RESTART_WAIT)
}

impl Running {
    /// Writes a request and reads its answer.
    async fn exchange(&mut self, frame: &[u8], limit: u64) -> Result<Response, String> {
        let head = header(frame.len(), limit).map_err(|error| error.to_string())?;
        let write = async {
            self.input.write_all(&head).await?;
            self.input.write_all(frame).await?;
            self.input.flush().await
        };
        write
            .await
            .map_err(|error| format!("cannot write a request: {error}"))?;
        let mut head = [0; HEADER_BYTES];
        self.output
            .read_exact(&mut head)
            .await
            .map_err(|error| format!("cannot read an answer: {error}"))?;
        let length = length_of(head, limit).map_err(|error| error.to_string())?;
        let mut answer = vec![0; length];
        self.output
            .read_exact(&mut answer)
            .await
            .map_err(|error| format!("cannot read an answer: {error}"))?;
        decode_response(&answer).map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_before_a_restart_doubles_up_to_its_ceiling() {
        assert_eq!(restart_wait(0), Duration::ZERO);
        assert_eq!(
            restart_wait(1),
            Duration::ZERO,
            "a first death costs no wait"
        );
        assert_eq!(restart_wait(2), FIRST_RESTART_WAIT);
        assert_eq!(restart_wait(3), FIRST_RESTART_WAIT * 2);
        assert_eq!(restart_wait(9), LONGEST_RESTART_WAIT, "12.8 s is past it");
        assert_eq!(restart_wait(u32::MAX), LONGEST_RESTART_WAIT);
    }
}

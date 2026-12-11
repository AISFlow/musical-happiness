//! The thread a parent starts its children on.
//!
//! A child asks the kernel to kill it when its parent ends (`PR_SET_PDEATHSIG`), and
//! that follows the thread that spawned it, not its process: it comes when that thread
//! ends. A thread of a runtime's blocking pool ends once it has been idle a while, and
//! a worker of the runtime may be handed to the blocking pool. So a parent starts its
//! children on a thread of its own that lasts as long as the parent does, on a runtime
//! of one thread: a [`Starter`]. Its work may then be asked for from any thread.

use std::io;

use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// The thread that starts the children of a parent and speaks with them, on a runtime
/// of its own; it ends when the starter is dropped, and its children with it.
#[derive(Debug)]
pub struct Starter {
    runtime: tokio::runtime::Handle,
    /// Dropped with the starter: the thread then ends.
    _stop: oneshot::Sender<()>,
}

/// The starter's thread has ended: only its own drop ends it, so a starter that is
/// still borrowed never says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended;

impl Starter {
    /// Starts the thread, named `name`, and its runtime.
    ///
    /// # Errors
    ///
    /// Fails if the thread or its runtime cannot be started.
    pub fn start(name: &str) -> io::Result<Self> {
        let (started, runtime) = std::sync::mpsc::sync_channel(1);
        let (stop, stopped) = oneshot::channel::<()>();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                let built = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match built {
                    Ok(runtime) => {
                        // The caller waits for it; if it is gone, nobody needs the thread.
                        if started.send(Ok(runtime.handle().clone())).is_ok() {
                            runtime.block_on(async {
                                // An error is the starter dropped: the end, as well.
                                let _stopped = stopped.await;
                            });
                        }
                    }
                    Err(error) => drop(started.send(Err(error))),
                }
            })?;
        let runtime = runtime
            .recv()
            .map_err(|_| io::Error::other("the thread that starts the children ended"))??;
        Ok(Self {
            runtime,
            _stop: stop,
        })
    }

    /// Runs `work` on the starter's thread, where the children it starts are started,
    /// and gives back what it ends with. Dropping the future aborts `work`: a child it
    /// started with `kill_on_drop` is killed.
    ///
    /// # Errors
    ///
    /// [`Ended`] if the starter's thread has ended.
    ///
    /// # Panics
    ///
    /// If `work` panics, with its panic.
    pub async fn run<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<T, Ended> {
        let mut running = Aborted(self.runtime.spawn(work));
        match (&mut running.0).await {
            Ok(done) => Ok(done),
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            // Only the starter's end cancels it.
            Err(_cancelled) => Err(Ended),
        }
    }
}

/// A task of the starter's that is aborted when it is dropped: its future, dropped,
/// kills its child.
struct Aborted<T>(JoinHandle<T>);

impl<T> Drop for Aborted<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

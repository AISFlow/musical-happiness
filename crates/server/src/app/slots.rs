//! How many exports, and how many imports, run at once: one per user, and a configured
//! number on the whole server.
//!
//! Both write and read whole archives on the server's disk and take its time; a user who
//! starts many, or many users at once, would take it from everyone else. A request over
//! a limit is refused at once (429) rather than queued: the client says when to try
//! again. A job whose input is still to arrive claims the user's place alone
//! ([`Slots::claim`]) and takes one of the server's once it has it ([`Claim::start`]):
//! a client that sends its file slowly holds no place of anyone else's. Blocking work a
//! job leaves running past its deadline keeps the job's place ([`Slot::hold`]).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::task::JoinHandle;

tokio::task_local! {
    /// The place of the job this task runs, for the blocking work it starts.
    static HOLDING: Arc<Running>;
}

/// Why a slot was not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Busy {
    /// The user has one running.
    User,
    /// The server runs as many as it may.
    Server,
}

/// The running jobs of one kind.
#[derive(Debug)]
pub(crate) struct Slots {
    inner: Arc<Mutex<Held>>,
}

#[derive(Debug)]
struct Held {
    /// How many may run on the server at once.
    capacity: usize,
    /// The users that have one claimed or running.
    users: HashSet<String>,
    /// How many run on the server.
    running: usize,
}

/// The places held; the set and the count have nothing a panic could leave half done.
fn lock(inner: &Mutex<Held>) -> MutexGuard<'_, Held> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Slots {
    /// Slots for `capacity` jobs on the server at once, at least one.
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Held {
                capacity: capacity.max(1),
                users: HashSet::new(),
                running: 0,
            })),
        }
    }

    /// How many slots of the server are held.
    pub(crate) fn held(&self) -> usize {
        lock(&self.inner).running
    }

    /// Takes a slot for the user, held until the [`Slot`] is dropped.
    pub(crate) fn take(&self, user_id: &str) -> Result<Slot, Busy> {
        self.claim(user_id)?.start()
    }

    /// Claims the user's place and none of the server's, held until the [`Claim`] is
    /// dropped: for a job whose input is still to arrive.
    pub(crate) fn claim(&self, user_id: &str) -> Result<Claim, Busy> {
        if !lock(&self.inner).users.insert(user_id.to_owned()) {
            return Err(Busy::User);
        }
        Ok(Claim {
            slots: Arc::clone(&self.inner),
            user_id: user_id.to_owned(),
        })
    }
}

/// A user's place, claimed while a job's input arrives; it is given back when this is
/// dropped, also when the request that holds it is cancelled.
#[derive(Debug)]
pub struct Claim {
    slots: Arc<Mutex<Held>>,
    user_id: String,
}

impl Claim {
    /// Takes a place on the server for the job the user's place was claimed for.
    ///
    /// # Errors
    ///
    /// Returns [`Busy::Server`] when the server runs as many as it may; the user's place
    /// is given back.
    pub(crate) fn start(self) -> Result<Slot, Busy> {
        {
            let mut held = lock(&self.slots);
            if held.running >= held.capacity {
                return Err(Busy::Server);
            }
            held.running += 1;
        }
        Ok(Slot {
            running: Arc::new(Running { claim: self }),
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        lock(&self.slots).users.remove(&self.user_id);
    }
}

/// A running job's place, the user's and one of the server's; both are given back when
/// this and every share of it are dropped, also when the request that holds it is
/// cancelled.
#[derive(Debug)]
pub struct Slot {
    running: Arc<Running>,
}

#[derive(Debug)]
struct Running {
    claim: Claim,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut held = lock(&self.claim.slots);
        held.running = held.running.saturating_sub(1);
    }
}

impl Slot {
    /// Another hold of the same place.
    pub(crate) fn share(&self) -> Self {
        Self {
            running: Arc::clone(&self.running),
        }
    }

    /// Runs `job` holding this place. The blocking work it starts with
    /// [`spawn_blocking_holding`] holds the place too, so work a deadline leaves running
    /// keeps it until that work ends, and the user's next job is refused until then.
    pub(crate) async fn hold<F: Future>(self, job: F) -> F::Output {
        HOLDING.scope(self.running, job).await
    }
}

/// [`tokio::task::spawn_blocking`] of `work`, which holds the place of the job this task
/// runs ([`Slot::hold`]), if it runs one, until it ends.
pub(crate) fn spawn_blocking_holding<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> JoinHandle<T> {
    let place = HOLDING.try_with(Arc::clone).ok();
    tokio::task::spawn_blocking(move || {
        let _place = place;
        work()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_per_user_and_the_capacity_on_the_server() {
        let slots = Slots::new(2);
        let first = slots.take("a").expect("a's first");
        assert_eq!(slots.take("a").err(), Some(Busy::User), "a's second");
        let second = slots.take("b").expect("b's first");
        assert_eq!(
            slots.take("c").err(),
            Some(Busy::Server),
            "the server is full"
        );
        drop(first);
        assert!(slots.take("c").is_ok(), "a's slot was given back");
        drop(second);
        assert!(slots.take("a").is_ok(), "and a may start again");
    }

    #[test]
    fn a_place_claimed_holds_the_users_and_none_of_the_servers() {
        let slots = Slots::new(1);
        let waiting = slots.claim("a").expect("a's claim");
        assert_eq!(slots.take("a").err(), Some(Busy::User), "a's second");
        let running = slots.take("b").expect("the server's one place is free");
        assert_eq!(slots.held(), 1);
        assert_eq!(
            waiting.start().err(),
            Some(Busy::Server),
            "a's job finds the server full once its input is there"
        );
        assert!(slots.claim("a").is_ok(), "and a's place was given back");
        drop(running);
        let started = slots.claim("a").and_then(Claim::start).expect("a runs");
        assert_eq!(slots.take("a").err(), Some(Busy::User));
        drop(started);
        assert_eq!(slots.held(), 0);
    }

    #[test]
    fn at_least_one_runs() {
        let slots = Slots::new(0);
        assert!(slots.take("a").is_ok());
    }
}

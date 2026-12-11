//! The deadline of a reading, where only the parent sees it: no child is started once
//! it has come, and an answer that comes in after it is none, however whole.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_confine::{MemoryBudget, Starter};
use tokio::sync::Semaphore;

use super::{Admission, ChildCommand};
use crate::Limits;
use crate::error::ReadError;

/// The magic, a creation and the end: the whole answer of an empty collection.
const EMPTY: &str =
    r"printf 'FVANKR01C\010\000\000\000\000\000\000\000\000\000\000\000E\000\000\000\000'";

fn shell(script: &str) -> ChildCommand {
    ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
    }
}

#[tokio::test]
async fn no_child_is_started_once_the_deadline_has_come() {
    let (starter, children) = (
        Starter::start("test").expect("a starter"),
        Semaphore::new(1),
    );
    let children = Arc::new(children);
    let memory = MemoryBudget::unbounded();
    let admission = Admission {
        children: &children,
        memory: &memory,
        starter: &starter,
    };
    // A place and memory are free at once, past the deadline as it is: no executable is
    // looked for, or it would be unavailable.
    let missing = ChildCommand::of_executable(PathBuf::from("/nonexistent/fvoci-child"));
    let read = admission
        .read(missing, Limits::default(), None, Instant::now())
        .await;
    assert!(matches!(read, Err(ReadError::TimedOut(_))), "{read:?}");
}

#[tokio::test]
async fn an_answer_that_comes_in_once_the_deadline_has_come_is_none() {
    let (starter, children) = (
        Starter::start("test").expect("a starter"),
        Semaphore::new(1),
    );
    let children = Arc::new(children);
    let memory = MemoryBudget::unbounded();
    let admission = Admission {
        children: &children,
        memory: &memory,
        starter: &starter,
    };
    // The child answers whole at 300 ms and ends; the starter's thread, held from 100 ms
    // to 1,100 ms, reads it after the deadline of 500 ms, and a wait for the answer polls
    // the answer first.
    let child = shell(&format!("sleep 0.3; {EMPTY}"));
    let deadline = Instant::now() + Duration::from_millis(500);
    let read = admission.read(child, Limits::default(), None, deadline);
    let hold = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let held = starter.run(async { std::thread::sleep(Duration::from_secs(1)) });
        held.await.expect("the starter's thread held");
    };
    let (read, ()) = tokio::join!(read, hold);
    assert!(matches!(read, Err(ReadError::TimedOut(_))), "{read:?}");
}

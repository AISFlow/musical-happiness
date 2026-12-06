//! How many children an extractor runs at once, what a call that finds them all busy
//! gets (shells standing in for the child), and the thread that starts them.

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fvoci_pdf_text::{ExtractError, Extractor, Limits, Truncation};

use crate::protocol::shell;

/// An extractor of `children` at once and `waiting` calls waiting, each child the shell
/// `script`, within `limits`.
fn extractor(script: &str, limits: Limits, children: usize, waiting: usize) -> Extractor {
    let children = NonZeroUsize::new(children).expect("children");
    Extractor::with_capacity(shell(script), limits, children, waiting)
}

/// A directory of this test alone.
fn scratch(name: &str) -> PathBuf {
    let directory =
        std::env::temp_dir().join(format!("fvoci-pdf-text-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("a scratch directory");
    directory
}

#[tokio::test]
async fn no_more_children_than_the_extractor_holds_read_at_once() {
    // Each child marks itself in a directory, counts the marks, and stays 0.4 s.
    let directory = scratch("children");
    let log = directory.with_extension("log");
    let script = format!(
        "cat >/dev/null; mkdir '{dir}/'$$; ls '{dir}' | wc -l >> '{log}'; sleep 0.4; \
         rmdir '{dir}/'$$",
        dir = directory.display(),
        log = log.display(),
    );
    let two = extractor(&script, Limits::default(), 2, 8);
    let pdf = || b"%PDF".to_vec();
    let _ = tokio::join!(two.extract(pdf()), two.extract(pdf()), two.extract(pdf()));
    let counts: Vec<usize> = std::fs::read_to_string(&log)
        .expect("the log")
        .split_whitespace()
        .map(|count| count.parse().expect("a count"))
        .collect();
    let _ = std::fs::remove_file(&log);
    let _ = std::fs::remove_dir_all(&directory);
    assert_eq!(counts.len(), 3, "{counts:?}");
    assert_eq!(counts.iter().max(), Some(&2), "{counts:?}");
}

#[tokio::test]
async fn a_call_behind_a_full_queue_is_busy_at_once() {
    let one = extractor("cat >/dev/null; sleep 1", Limits::default(), 1, 1);
    let pdf = || b"%PDF".to_vec();
    let (_, _, third) = tokio::join!(one.extract(pdf()), one.extract(pdf()), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let started = Instant::now();
        (one.extract(pdf()).await, started.elapsed())
    });
    let (result, waited) = third;
    let error = result.expect_err("busy");
    assert!(matches!(error, ExtractError::Busy { .. }), "{error:?}");
    assert!(waited < Duration::from_millis(200), "{waited:?}");
}

#[tokio::test]
async fn a_call_that_waits_past_the_wall_time_is_busy() {
    // One child at a time, each killed at 0.6 s. The first call's child ends at 0.6 s;
    // the second call, from 0.2 s, starts its child then, which ends at 1.2 s. The
    // third, from 0.3 s, would start at 1.2 s: past its own wait of 0.6 s.
    let limits = Limits {
        wall_time: Duration::from_millis(600),
        ..Limits::default()
    };
    let one = extractor("cat >/dev/null; exec sleep 30", limits, 1, 2);
    let after = |delay: u64| {
        let one = &one;
        async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let started = Instant::now();
            (one.extract(b"%PDF".to_vec()).await, started.elapsed())
        }
    };
    let (first, second, third) = tokio::join!(after(0), after(200), after(300));
    for (result, _) in [&first, &second] {
        assert!(
            matches!(result, Err(ExtractError::TimedOut(_))),
            "{result:?}"
        );
    }
    let (result, waited) = third;
    assert!(
        matches!(result, Err(ExtractError::Busy { .. })),
        "{result:?}"
    );
    assert!(waited >= limits.wall_time, "{waited:?}");
}

#[test]
fn a_child_outlives_the_thread_that_asked_for_it() {
    // A runtime of one worker whose idle threads end after 50 ms. The reading's task
    // asks for its child on the worker; then another task blocks in place there long
    // enough for a new worker to take the old one's place, which turns the old one into a
    // thread of the blocking pool, and it ends while the child reads (some 2 s). The
    // child dies with the thread that started it: not the worker, the extractor's own.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_keep_alive(Duration::from_millis(50))
        .enable_all()
        .build()
        .expect("a runtime");
    let pdf = crate::hostile::bombs_after("before the bombs", 2);
    let extraction = runtime.block_on(async {
        let extractor = Arc::new(Extractor::new(crate::child(), Limits::default()));
        let reading = tokio::spawn(async move { extractor.extract(pdf).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let blocked = || std::thread::sleep(Duration::from_millis(200));
        tokio::spawn(async move { tokio::task::block_in_place(blocked) })
            .await
            .expect("blocked in place");
        reading.await.expect("the reading's task")
    });
    let extraction = extraction.expect("the child read to its end");
    assert_eq!(crate::texts(&extraction)[0], (1, "before the bombs"));
    assert_eq!(extraction.truncated(), None::<Truncation>);
}

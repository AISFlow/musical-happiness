//! A writer to the object store whose waits on the bucket are watched, as
//! [`super::S3Files::watched`] watches a request: when it has held the bytes it was given,
//! or the end of the upload, for [`UNANSWERED_FOR`] it tells the readiness check.
//!
//! Only the stretches in which the writer itself is pending count: the bucket's multipart
//! upload being created, the parts in flight being as many as may be, the last part or
//! the one `PUT` of a small file being answered. The time the upload's reader takes to
//! give its bytes is no wait on the bucket and does not count.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use tokio::io::AsyncWrite;
use tokio::time::Sleep;

use crate::storage::UNANSWERED_FOR;

/// `inner`, whose waits on the bucket bump `failure_epoch` once they have gone on for
/// [`UNANSWERED_FOR`]: once a wait, however long it goes on.
pub(super) struct WatchedWriter<W> {
    /// The writer to the bucket.
    inner: W,
    /// What the readiness check reads ([`super::S3Files::note_failure`]).
    failure_epoch: Arc<AtomicU64>,
    /// The wait under way, if the writer is pending: when it has gone on too long, and
    /// whether that was told.
    wait: Option<(Pin<Box<Sleep>>, bool)>,
}

impl<W> WatchedWriter<W> {
    pub(super) fn new(inner: W, failure_epoch: Arc<AtomicU64>) -> Self {
        Self {
            inner,
            failure_epoch,
            wait: None,
        }
    }

    /// Passes on `poll`, what the writer answered, keeping the time of a wait: a wait
    /// ends with an answer, and one that goes on for [`UNANSWERED_FOR`] is told.
    fn watch<T>(&mut self, cx: &mut Context<'_>, poll: Poll<T>) -> Poll<T> {
        if poll.is_ready() {
            self.wait = None;
            return poll;
        }
        let (until, told) = self
            .wait
            .get_or_insert_with(|| (Box::pin(tokio::time::sleep(UNANSWERED_FOR)), false));
        // Polled for the waker too: the task wakes when the time is up.
        if !*told && until.as_mut().poll(cx).is_ready() {
            *told = true;
            tracing::warn!(
                after = ?UNANSWERED_FOR,
                "an upload to the object store has no answer yet"
            );
            self.failure_epoch.fetch_add(1, Ordering::Release);
        }
        Poll::Pending
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for WatchedWriter<W> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_write(cx, buf);
        this.watch(cx, poll)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_flush(cx);
        this.watch(cx, poll)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.inner).poll_shutdown(cx);
        this.watch(cx, poll)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tokio::io::{AsyncRead, AsyncWriteExt as _, ReadBuf};

    use super::*;

    /// A bucket that holds the bytes it is given for `write`, and the end of the upload
    /// for `shutdown`, counted from when it is made.
    struct SlowBucket {
        write: Pin<Box<Sleep>>,
        shutdown: Pin<Box<Sleep>>,
    }

    impl SlowBucket {
        fn new(write: Duration, shutdown: Duration) -> Self {
            Self {
                write: Box::pin(tokio::time::sleep(write)),
                shutdown: Box::pin(tokio::time::sleep(shutdown)),
            }
        }
    }

    impl AsyncWrite for SlowBucket {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<std::io::Result<usize>> {
            self.write.as_mut().poll(cx).map(|()| Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<std::io::Result<()>> {
            self.shutdown.as_mut().poll(cx).map(Ok)
        }
    }

    /// An upload whose bytes come `after` it is made, then end.
    struct SlowUpload {
        after: Pin<Box<Sleep>>,
        given: bool,
    }

    impl AsyncRead for SlowUpload {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            std::task::ready!(self.after.as_mut().poll(cx));
            if !self.given {
                buf.put_slice(b"the bytes of the file");
                self.given = true;
            }
            Poll::Ready(Ok(()))
        }
    }

    /// How many waits writing and ending an upload to `bucket` told.
    async fn told(bucket: SlowBucket) -> u64 {
        let epoch = Arc::new(AtomicU64::new(0));
        let mut writer = WatchedWriter::new(bucket, Arc::clone(&epoch));
        writer.write_all(b"bytes").await.expect("written");
        writer.shutdown().await.expect("ended");
        epoch.load(Ordering::Acquire)
    }

    #[tokio::test(start_paused = true)]
    async fn a_bucket_that_holds_the_bytes_four_seconds_is_told_once() {
        let long = UNANSWERED_FOR + Duration::from_secs(1);
        let longer = 3 * UNANSWERED_FOR;
        assert_eq!(told(SlowBucket::new(long, Duration::ZERO)).await, 1);
        assert_eq!(told(SlowBucket::new(longer, Duration::ZERO)).await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_bucket_that_holds_the_end_of_the_upload_four_seconds_is_told() {
        let long = UNANSWERED_FOR + Duration::from_secs(1);
        assert_eq!(told(SlowBucket::new(Duration::ZERO, long)).await, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_bucket_that_answers_within_four_seconds_is_not_told() {
        let short = UNANSWERED_FOR.saturating_sub(Duration::from_millis(500));
        assert_eq!(told(SlowBucket::new(short, short)).await, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn the_time_the_upload_takes_to_come_is_no_wait_on_the_bucket() {
        let epoch = Arc::new(AtomicU64::new(0));
        let mut upload = SlowUpload {
            after: Box::pin(tokio::time::sleep(3 * UNANSWERED_FOR)),
            given: false,
        };
        let mut writer = WatchedWriter::new(tokio::io::sink(), Arc::clone(&epoch));
        let copied = tokio::io::copy(&mut upload, &mut writer)
            .await
            .expect("copied");
        writer.shutdown().await.expect("ended");
        assert_eq!(copied, 21);
        assert_eq!(
            epoch.load(Ordering::Acquire),
            0,
            "a slow upload is no wait on the bucket"
        );
    }
}

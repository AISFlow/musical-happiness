//! A page's run on the worker: decoding and recognition on a blocking thread, which holds
//! the execution slot and the page's queue place until it ends, and the page's answer by its
//! deadline.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use axum::Json;
use axum::body::Bytes;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use tokio::sync::OwnedSemaphorePermit;
use tokio::task::JoinHandle;
use tokio::time::Instant as Deadline;

use crate::engine::{PageRecognizer, RecognizeError};
use crate::http::{GaugeGuard, QueuePlace, image_error_response, json_error};
use crate::image_guard::{ImageError, ImageLimits, decode_rgb};
use crate::types::{Language, PageResponse};

/// A page whose body was read and whose header passed, holding the execution slot.
pub(crate) struct ReadyPage {
    pub(crate) exec_permit: OwnedSemaphorePermit,
    pub(crate) body: Bytes,
    pub(crate) hint: Option<Language>,
}

/// How a page's run ended, and when.
pub(crate) struct Finished {
    outcome: Result<PageResponse, WorkerError>,
    at: Deadline,
}

pub(crate) enum WorkerError {
    Image(ImageError),
    Engine(RecognizeError),
}

/// What the worker needs of the service to run a page.
pub(crate) struct Worker {
    pub(crate) engine: Arc<dyn PageRecognizer>,
    pub(crate) in_flight: Arc<AtomicUsize>,
    pub(crate) limits: ImageLimits,
}

/// Runs `page` on a blocking thread. The run keeps the execution slot and the page's queue
/// `place` until it ends, also after the page was answered 504: a worker still busy keeps
/// the place, so the queue never admits more pages than it can run.
pub(crate) fn spawn_ocr_worker(
    worker: Worker,
    page: ReadyPage,
    place: QueuePlace,
    cancelled: Arc<AtomicBool>,
) -> JoinHandle<Finished> {
    tokio::task::spawn_blocking(move || {
        let ReadyPage {
            exec_permit: _exec_permit,
            body,
            hint,
        } = page;
        let _place = place;
        let _flight_guard = GaugeGuard::enter(&worker.in_flight);
        let outcome = run_page(&*worker.engine, &body, hint, worker.limits, &cancelled);
        Finished {
            outcome,
            at: Deadline::now(),
        }
    })
}

/// Decodes and recognizes a page, unless it was cancelled before the worker took it.
fn run_page(
    engine: &dyn PageRecognizer,
    body: &[u8],
    hint: Option<Language>,
    limits: ImageLimits,
    cancelled: &AtomicBool,
) -> Result<PageResponse, WorkerError> {
    // The caller left, or the time ran out, while the run waited for a thread.
    if cancelled.load(Ordering::Relaxed) {
        return Err(WorkerError::Engine(RecognizeError::Cancelled));
    }
    let decode_start = Instant::now();
    let rgb = decode_rgb(body, limits).map_err(WorkerError::Image)?;
    let decode_ms = u64::try_from(decode_start.elapsed().as_millis()).unwrap_or(u64::MAX);
    let mut response = engine
        .recognize_page(&rgb, hint, cancelled)
        .map_err(WorkerError::Engine)?;
    response.timings_ms.decode = decode_ms;
    response.timings_ms.total = response.timings_ms.total.saturating_add(decode_ms);
    Ok(response)
}

/// Answers the page by `deadline`: with what its run gave if the run ended in time, and
/// 504 if it did not, cancelling the run, or if it ended after the deadline though this
/// handler saw it only later.
pub(crate) async fn await_worker(
    deadline: Deadline,
    worker: JoinHandle<Finished>,
    cancelled: &AtomicBool,
) -> Response {
    match tokio::time::timeout_at(deadline, worker).await {
        Ok(Ok(Finished { at, .. })) if at > deadline => page_timeout_response(),
        Ok(Ok(Finished { outcome, .. })) => outcome_response(outcome),
        Ok(Err(join_error)) => {
            tracing::error!(error = %join_error, "OCR worker task panicked");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "worker_failed",
                "OCR worker task terminated unexpectedly",
            )
        }
        Err(_elapsed) => {
            cancelled.store(true, Ordering::Relaxed);
            page_timeout_response()
        }
    }
}

fn outcome_response(outcome: Result<PageResponse, WorkerError>) -> Response {
    match outcome {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(WorkerError::Image(error)) => image_error_response(&error),
        Err(WorkerError::Engine(RecognizeError::Cancelled)) => page_timeout_response(),
        Err(WorkerError::Engine(RecognizeError::Inference(message))) => {
            tracing::error!(error = %message, "OCR inference failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "inference_failed",
                "OCR inference failed",
            )
        }
    }
}

fn page_timeout_response() -> Response {
    json_error(
        StatusCode::GATEWAY_TIMEOUT,
        "page_timeout",
        "page exceeded per-page time limit",
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use axum::http::StatusCode;
    use image::RgbImage;
    use tokio::time::Instant as Deadline;

    use super::{Finished, WorkerError, await_worker, run_page};
    use crate::engine::{PageRecognizer, RecognizeError};
    use crate::image_guard::ImageLimits;
    use crate::types::{
        ImageSize, Language, LanguageGuess, LanguageSource, PageResponse, TimingsMs,
    };

    fn page() -> PageResponse {
        PageResponse {
            language: LanguageGuess {
                code: Language::Ko,
                confidence: 1.0,
                source: LanguageSource::Forced,
            },
            page_needs: Vec::new(),
            image: ImageSize {
                width: 1,
                height: 1,
            },
            regions: Vec::new(),
            text: String::new(),
            timings_ms: TimingsMs::default(),
        }
    }

    /// A run that already ended, at `at`.
    async fn ended_at(at: Deadline) -> tokio::task::JoinHandle<Finished> {
        let worker = tokio::spawn(async move {
            Finished {
                outcome: Ok(page()),
                at,
            }
        });
        while !worker.is_finished() {
            tokio::task::yield_now().await;
        }
        worker
    }

    #[tokio::test]
    async fn a_page_done_after_its_deadline_is_out_of_time_however_late_it_is_seen() {
        let deadline = Deadline::now();
        let late = ended_at(deadline + Duration::from_millis(1)).await;
        let response = await_worker(deadline, late, &AtomicBool::new(false)).await;
        assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);

        // Done before its deadline, seen after it: answered.
        let deadline = Deadline::now() + Duration::from_millis(30);
        let in_time = ended_at(Deadline::now()).await;
        tokio::time::sleep_until(deadline + Duration::from_millis(20)).await;
        let response = await_worker(deadline, in_time, &AtomicBool::new(false)).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    /// An engine a cancelled page must not reach: reaching it is an error.
    struct NeverCalled;

    impl PageRecognizer for NeverCalled {
        fn recognize_page(
            &self,
            _image: &RgbImage,
            _hint: Option<Language>,
            _cancelled: &AtomicBool,
        ) -> Result<PageResponse, RecognizeError> {
            Err(RecognizeError::Inference("reached the engine".to_owned()))
        }
    }

    #[test]
    fn a_page_cancelled_before_its_run_is_not_decoded() {
        // Not an image: decoding it would have answered 400 corrupt_image.
        let outcome = run_page(
            &NeverCalled,
            b"\x89PNG\r\n\x1a\n broken",
            None,
            ImageLimits::default(),
            &AtomicBool::new(true),
        );
        assert!(matches!(
            outcome,
            Err(WorkerError::Engine(RecognizeError::Cancelled))
        ));
    }
}

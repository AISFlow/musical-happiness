//! Axum HTTP router and defensive limits for `GET /health` and `POST /v1/ocr/page`.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::{Body, Bytes, HttpBody as _};
use axum::extract::{Extension, Query, Request, State};
use axum::http::header::{AUTHORIZATION, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use bytes::BytesMut;
use serde::Deserialize;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant as Deadline;

use crate::auth::BearerKey;
use crate::engine::{PageRecognizer, RecognizeError};
use crate::image_guard::{ImageError, ImageLimits, decode_rgb, inspect_header};
use crate::types::{ErrorBody, HealthResponse, Language};

/// Default queue depth beyond the single active page.
pub const DEFAULT_MAX_QUEUE: usize = 4;

/// Default per-page wall-clock time limit, from admission: the body's upload, the wait for
/// the worker and recognition.
pub const DEFAULT_PAGE_TIMEOUT: Duration = Duration::from_secs(60);

/// Default `Retry-After` header value in seconds when the queue is full.
pub const DEFAULT_RETRY_AFTER_SECS: u64 = 10;

/// HTTP-layer defensive configuration.
#[derive(Debug, Clone, Copy)]
pub struct ServiceLimits {
    /// Body size, pixel count, and side length limits.
    pub image: ImageLimits,
    /// Maximum number of requests allowed to wait behind the active page.
    pub max_queue: usize,
    /// End-to-end per-page time limit from admission (upload, queue wait and recognition).
    pub page_timeout: Duration,
    /// Value sent in `Retry-After` on `429 Too Many Requests`.
    pub retry_after_secs: u64,
}

impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            image: ImageLimits::default(),
            max_queue: DEFAULT_MAX_QUEUE,
            page_timeout: DEFAULT_PAGE_TIMEOUT,
            retry_after_secs: DEFAULT_RETRY_AFTER_SECS,
        }
    }
}

/// Shared state mounted on the Axum router.
#[derive(Clone)]
pub struct AppState {
    engine: Arc<dyn PageRecognizer>,
    api_key: BearerKey,
    limits: ServiceLimits,
    /// Total capacity = 1 executing + `max_queue` waiting.
    queue_slots: Arc<Semaphore>,
    /// Strictly 1 page executing ONNX inference at a time.
    exec_slot: Arc<Semaphore>,
    in_flight: Arc<AtomicUsize>,
    queued: Arc<AtomicUsize>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppState")
            .field("limits", &self.limits)
            .field("in_flight", &self.in_flight.load(Ordering::Relaxed))
            .field("queued", &self.queued.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl AppState {
    /// Creates router state wrapping `engine`, `api_key`, and `limits`.
    pub fn new(engine: Arc<dyn PageRecognizer>, api_key: BearerKey, limits: ServiceLimits) -> Self {
        let total_slots = limits.max_queue.saturating_add(1);
        Self {
            engine,
            api_key,
            limits,
            queue_slots: Arc::new(Semaphore::new(total_slots)),
            exec_slot: Arc::new(Semaphore::new(1)),
            in_flight: Arc::new(AtomicUsize::new(0)),
            queued: Arc::new(AtomicUsize::new(0)),
        }
    }
}

/// Builds the Axum router for the OCR lane HTTP API.
///
/// A page request is admitted (bearer key, then a place in the queue) before its body is
/// read, so neither a caller without the key nor one the full queue turns away makes the
/// lane buffer an image. The handler reads the body itself, within the page's time limit
/// and the body cap, so a stalled upload gives its place back and every oversized body gets
/// the same JSON 413.
pub fn build_router(state: AppState) -> Router {
    let page = post(ocr_page).layer(middleware::from_fn_with_state(state.clone(), admit));
    Router::new()
        .route("/health", get(health))
        .route("/v1/ocr/page", page)
        .with_state(state)
}

/// A place among the executing and waiting pages, held until the page is answered (the
/// permit frees the place when the last clone drops), and when the page's time runs out,
/// counted from its admission.
#[derive(Clone)]
struct QueuePlace {
    _permit: Arc<OwnedSemaphorePermit>,
    deadline: Deadline,
}

/// Checks the bearer key in constant time and takes a queue place, before the body is read.
async fn admit(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let authorization = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    if !state.api_key.matches_header(authorization) {
        return unauthorized_response();
    }
    let Ok(permit) = Arc::clone(&state.queue_slots).try_acquire_owned() else {
        return queue_full_response(state.limits.retry_after_secs);
    };
    request.extensions_mut().insert(QueuePlace {
        _permit: Arc::new(permit),
        deadline: Deadline::now() + state.limits.page_timeout,
    });
    next.run(request).await
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    lang_hint: Option<String>,
}

/// Raises a page's cancellation flag when dropped: once the page is answered, and when its
/// caller goes away and the request is dropped while the worker still recognizes it.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Why a page is answered with an error before it reaches the worker.
enum Refusal {
    /// The language hint did not parse.
    BadHint(String),
    /// The body broke a limit of the image guard, or was too large.
    Image(ImageError),
    /// The connection failed before the body ended.
    BodyUnreadable(String),
    /// The body did not arrive within the page's time.
    BodyTimeout,
    /// The worker is shutting down.
    ShuttingDown,
    /// The page's time ran out while it waited for the worker.
    QueueTimeout,
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        match self {
            Self::BadHint(message) => {
                json_error(StatusCode::BAD_REQUEST, "invalid_language_hint", message)
            }
            Self::Image(error) => image_error_response(&error),
            Self::BodyUnreadable(message) => {
                json_error(StatusCode::BAD_REQUEST, "body_unreadable", message)
            }
            Self::BodyTimeout => json_error(
                StatusCode::REQUEST_TIMEOUT,
                "body_timeout",
                "page body did not arrive within the time limit",
            ),
            Self::ShuttingDown => json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "OCR worker is shutting down",
            ),
            Self::QueueTimeout => json_error(
                StatusCode::GATEWAY_TIMEOUT,
                "page_timeout",
                "page exceeded time limit while waiting in queue",
            ),
        }
    }
}

/// Reads the body frame by frame, refusing it as soon as it passes `limit` bytes (or
/// declares more).
async fn read_body(mut body: Body, limit: usize) -> Result<Bytes, Refusal> {
    let too_large = |actual| Refusal::Image(ImageError::BodyTooLarge { actual, limit });
    let declared = usize::try_from(body.size_hint().lower()).unwrap_or(usize::MAX);
    if declared > limit {
        return Err(too_large(declared));
    }
    let mut collected = BytesMut::new();
    while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let frame = frame.map_err(|error| Refusal::BodyUnreadable(error.to_string()))?;
        let Ok(data) = frame.into_data() else {
            continue;
        };
        let read = collected.len().saturating_add(data.len());
        if read > limit {
            return Err(too_large(read));
        }
        collected.extend_from_slice(&data);
    }
    Ok(collected.freeze())
}

/// RAII counter guard ensuring atomic gauge decrements on every exit path.
struct GaugeGuard(Arc<AtomicUsize>);

impl GaugeGuard {
    fn enter(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(Arc::clone(counter))
    }
}

impl Drop for GaugeGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn health(State(state): State<AppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        ready: true,
        in_flight: state.in_flight.load(Ordering::Relaxed),
        queued: state.queued.load(Ordering::Relaxed),
        max_queue: state.limits.max_queue,
    })
}

async fn ocr_page(
    State(state): State<AppState>,
    Extension(place): Extension<QueuePlace>,
    Query(query): Query<PageQuery>,
    body: Body,
) -> Response {
    let deadline = place.deadline;
    let _place = place;
    let page = match prepare_page(&state, deadline, query.lang_hint.as_deref(), body).await {
        Ok(page) => page,
        Err(refusal) => return refusal.into_response(),
    };
    let cancel = CancelOnDrop(Arc::new(AtomicBool::new(false)));
    let worker = spawn_ocr_worker(&state, page, Arc::clone(&cancel.0));
    await_worker(deadline, worker, &cancel.0).await
}

/// A page whose body was read and whose header passed, holding the execution slot.
struct ReadyPage {
    exec_permit: OwnedSemaphorePermit,
    body: Bytes,
    hint: Option<Language>,
}

/// Parses the hint, reads the body within the page's time and under the cap, checks its
/// magic bytes and header-only pixel cap, and waits for the execution slot.
async fn prepare_page(
    state: &AppState,
    deadline: Deadline,
    raw_hint: Option<&str>,
    body: Body,
) -> Result<ReadyPage, Refusal> {
    let hint = match raw_hint {
        Some(raw) if !raw.trim().is_empty() => Some(
            raw.parse::<Language>()
                .map_err(|error| Refusal::BadHint(error.to_string()))?,
        ),
        _ => None,
    };
    let read = read_body(body, state.limits.image.max_body_bytes);
    let body = tokio::time::timeout_at(deadline, read)
        .await
        .map_err(|_elapsed| Refusal::BodyTimeout)??;
    inspect_header(&body, state.limits.image).map_err(Refusal::Image)?;

    let _queued_guard = GaugeGuard::enter(&state.queued);
    let exec_permit =
        match tokio::time::timeout_at(deadline, Arc::clone(&state.exec_slot).acquire_owned()).await
        {
            Ok(Ok(permit)) => permit,
            Ok(Err(_closed)) => return Err(Refusal::ShuttingDown),
            Err(_elapsed) => return Err(Refusal::QueueTimeout),
        };
    Ok(ReadyPage {
        exec_permit,
        body,
        hint,
    })
}

fn spawn_ocr_worker(
    state: &AppState,
    page: ReadyPage,
    cancelled: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<Result<crate::types::PageResponse, WorkerError>> {
    let engine = Arc::clone(&state.engine);
    let in_flight = Arc::clone(&state.in_flight);
    let limits = state.limits.image;
    tokio::task::spawn_blocking(move || {
        // Hold the execution permit until the blocking task actually finishes, even on timeout,
        // so ONNX sessions never execute two pages concurrently.
        let ReadyPage {
            exec_permit: _exec_permit,
            body,
            hint,
        } = page;
        let _flight_guard = GaugeGuard::enter(&in_flight);

        let decode_start = Instant::now();
        let rgb = decode_rgb(&body, limits).map_err(WorkerError::Image)?;
        let decode_ms = u64::try_from(decode_start.elapsed().as_millis()).unwrap_or(u64::MAX);

        let mut response = engine
            .recognize_page(&rgb, hint, &cancelled)
            .map_err(WorkerError::Engine)?;
        response.timings_ms.decode = decode_ms;
        response.timings_ms.total = response.timings_ms.total.saturating_add(decode_ms);
        Ok(response)
    })
}

async fn await_worker(
    deadline: Deadline,
    worker: tokio::task::JoinHandle<Result<crate::types::PageResponse, WorkerError>>,
    cancelled: &AtomicBool,
) -> Response {
    match tokio::time::timeout_at(deadline, worker).await {
        Ok(Ok(Ok(response))) => (StatusCode::OK, Json(response)).into_response(),
        Ok(Ok(Err(WorkerError::Image(error)))) => image_error_response(&error),
        Ok(Ok(Err(WorkerError::Engine(RecognizeError::Cancelled)))) => json_error(
            StatusCode::GATEWAY_TIMEOUT,
            "page_timeout",
            "page exceeded per-page time limit",
        ),
        Ok(Ok(Err(WorkerError::Engine(RecognizeError::Inference(message))))) => {
            tracing::error!(error = %message, "OCR inference failed");
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "inference_failed",
                "OCR inference failed",
            )
        }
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
            json_error(
                StatusCode::GATEWAY_TIMEOUT,
                "page_timeout",
                "page exceeded per-page time limit",
            )
        }
    }
}

enum WorkerError {
    Image(ImageError),
    Engine(RecognizeError),
}

fn unauthorized_response() -> Response {
    let mut response = json_error(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "missing or invalid bearer token",
    );
    response
        .headers_mut()
        .insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

fn queue_full_response(retry_after_secs: u64) -> Response {
    let mut response = json_error(
        StatusCode::TOO_MANY_REQUESTS,
        "queue_full",
        "OCR lane queue is full; retry later",
    );
    if let Ok(value) = HeaderValue::from_str(&retry_after_secs.to_string()) {
        response.headers_mut().insert(RETRY_AFTER, value);
    }
    response
}

fn image_error_response(error: &ImageError) -> Response {
    let (status, code) = match error {
        ImageError::EmptyBody => (StatusCode::BAD_REQUEST, "empty_body"),
        ImageError::BodyTooLarge { .. } => (StatusCode::PAYLOAD_TOO_LARGE, "body_too_large"),
        ImageError::UnsupportedFormat => (StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_format"),
        ImageError::PixelCapExceeded { .. } => {
            (StatusCode::UNPROCESSABLE_ENTITY, "pixel_cap_exceeded")
        }
        ImageError::ZeroDimension { .. } => (StatusCode::BAD_REQUEST, "invalid_dimensions"),
        ImageError::Corrupt(_) => (StatusCode::BAD_REQUEST, "corrupt_image"),
    };
    json_error(status, code, error.to_string())
}

fn json_error(status: StatusCode, code: &'static str, message: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(code, message))).into_response()
}

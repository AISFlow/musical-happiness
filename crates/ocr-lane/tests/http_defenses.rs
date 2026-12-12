//! HTTP API and defensive limit refusal tests (no ONNX models required; run in CI).

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::{Body, Bytes, to_bytes};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use image::{ImageFormat, Rgb, RgbImage};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tower::ServiceExt as _;

use fvoci_ocr_lane::auth::{BearerKey, KeyError};
use fvoci_ocr_lane::engine::{PageRecognizer, RecognizeError};
use fvoci_ocr_lane::http::{AppState, ServiceLimits, build_router};
use fvoci_ocr_lane::image_guard::ImageLimits;
use fvoci_ocr_lane::types::{
    ErrorBody, HealthResponse, ImageSize, Language, LanguageGuess, LanguageSource, PageResponse,
    PixelBox, Region, RegionSource, TimingsMs,
};

const TEST_KEY: &str = "test-ocr-lane-key-0123456789abcdef";

#[derive(Debug)]
struct InstantFakeEngine;

impl PageRecognizer for InstantFakeEngine {
    fn recognize_page(
        &self,
        image: &RgbImage,
        hint: Option<Language>,
        _cancelled: &AtomicBool,
    ) -> Result<PageResponse, RecognizeError> {
        let lang = hint.unwrap_or(Language::Ko);
        Ok(PageResponse {
            language: LanguageGuess {
                code: lang,
                confidence: 0.98,
                source: LanguageSource::Detected,
            },
            page_needs: Vec::new(),
            image: ImageSize {
                width: image.width(),
                height: image.height(),
            },
            regions: vec![Region {
                label: "text".to_owned(),
                bbox: PixelBox::new(0, 0, image.width(), image.height()),
                text: "fake text".to_owned(),
                confidence: 0.98,
                source: RegionSource::Tier1,
                needs: None,
            }],
            text: "fake text".to_owned(),
            timings_ms: TimingsMs::default(),
        })
    }
}

struct BlockingFakeEngine {
    started: Arc<Notify>,
    release: Arc<Notify>,
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
    saw_cancel: Arc<AtomicBool>,
}

impl PageRecognizer for BlockingFakeEngine {
    fn recognize_page(
        &self,
        image: &RgbImage,
        _hint: Option<Language>,
        cancelled: &AtomicBool,
    ) -> Result<PageResponse, RecognizeError> {
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_active.fetch_max(now, Ordering::SeqCst);
        self.started.notify_one();

        let runtime = tokio::runtime::Handle::current();
        let released = runtime.block_on(async {
            loop {
                if cancelled.load(Ordering::Relaxed) {
                    self.saw_cancel.store(true, Ordering::SeqCst);
                    return false;
                }
                if tokio::time::timeout(Duration::from_millis(15), self.release.notified())
                    .await
                    .is_ok()
                {
                    return true;
                }
            }
        });
        self.active.fetch_sub(1, Ordering::SeqCst);

        if !released {
            return Err(RecognizeError::Cancelled);
        }
        InstantFakeEngine.recognize_page(image, None, cancelled)
    }
}

/// A fake engine that, like a long ONNX run, never looks at its cancellation flag: it
/// finishes only once released, and from then on at once.
struct UncancellableFakeEngine {
    released: Arc<AtomicBool>,
}

impl PageRecognizer for UncancellableFakeEngine {
    fn recognize_page(
        &self,
        image: &RgbImage,
        _hint: Option<Language>,
        cancelled: &AtomicBool,
    ) -> Result<PageResponse, RecognizeError> {
        while !self.released.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        InstantFakeEngine.recognize_page(image, None, cancelled)
    }
}

/// Raises a flag when the test ends, passed or failed, so no worker is left waiting on it.
struct RaiseOnDrop(Arc<AtomicBool>);

impl Drop for RaiseOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn encode_test_image(format: ImageFormat, width: u32, height: u32) -> Vec<u8> {
    let img = RgbImage::from_pixel(width, height, Rgb([250, 250, 250]));
    let mut buf = Cursor::new(Vec::new());
    img.write_to(&mut buf, format).expect("encode test image");
    buf.into_inner()
}

/// Builds a tiny valid-looking PNG whose `IHDR` declares `width x height` (decompression bomb).
fn craft_png_header_bomb(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    // IHDR length = 13
    out.extend_from_slice(&13_u32.to_be_bytes());
    let mut ihdr = Vec::with_capacity(17);
    ihdr.extend_from_slice(b"IHDR");
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]); // 8-bit RGB
    let crc = crc32_ieee(&ihdr);
    out.extend_from_slice(&ihdr);
    out.extend_from_slice(&crc.to_be_bytes());
    // Minimal IDAT chunk + IEND so standard PNG header parsers read IHDR cleanly.
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(b"IDAT");
    out.extend_from_slice(&crc32_ieee(b"IDAT").to_be_bytes());
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&crc32_ieee(b"IEND").to_be_bytes());
    out
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn default_router(limits: ServiceLimits) -> axum::Router {
    let key = BearerKey::parse(TEST_KEY).expect("valid test key");
    build_router(AppState::new(Arc::new(InstantFakeEngine), key, limits))
}

async fn read_json<T: serde::de::DeserializeOwned>(response: axum::response::Response) -> T {
    let bytes = to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("read response body");
    serde_json::from_slice(&bytes).expect("parse JSON response")
}

#[test]
fn bearer_key_validates_format_redacts_debug_and_strips_single_newline() {
    let key = BearerKey::parse(&format!("{TEST_KEY}\n")).expect("key with trailing newline parses");
    assert!(
        key.matches_header(Some(&format!("Bearer {TEST_KEY}"))),
        "exact bearer token matches"
    );
    assert!(
        key.matches_header(Some(&format!("bearer {TEST_KEY}"))),
        "case-insensitive Bearer scheme matches"
    );
    assert!(
        key.matches_header(Some(&format!("Bearer   {TEST_KEY}"))),
        "several spaces after the scheme (RFC 6750: 1*SP)"
    );
    assert!(
        !key.matches_header(Some("Bearer    ")),
        "spaces alone are no token"
    );
    assert!(
        !key.matches_header(Some("Bearer wrong-length")),
        "different-length token rejected"
    );
    assert!(
        !key.matches_header(Some("Bearer test-ocr-lane-key-0123456789abcde0")),
        "same-length wrong token rejected"
    );
    assert!(
        !format!("{key:?}").contains(TEST_KEY),
        "Debug output must never expose the bearer key"
    );
    assert!(
        matches!(BearerKey::parse("short"), Err(KeyError::TooShort)),
        "short key rejected"
    );
    assert!(
        matches!(
            BearerKey::parse("contains space 123456"),
            Err(KeyError::InvalidCharacters)
        ),
        "whitespace inside key rejected"
    );
}

#[tokio::test]
async fn health_is_unauthenticated_and_valid_png_and_jpeg_succeed() {
    let app = default_router(ServiceLimits::default());

    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .expect("build health req"),
        )
        .await
        .expect("health call");
    assert_eq!(health_resp.status(), StatusCode::OK, "/health returns 200");
    let health: HealthResponse = read_json(health_resp).await;
    assert_eq!(health.status, "ok", "health status ok");
    assert!(health.ready, "service reports ready");

    for (format, name) in [(ImageFormat::Png, "png"), (ImageFormat::Jpeg, "jpeg")] {
        let body = encode_test_image(format, 32, 24);
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ocr/page?lang_hint=ja")
                    .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                    .body(Body::from(body))
                    .expect("build ocr req"),
            )
            .await
            .expect("ocr call");
        assert_eq!(resp.status(), StatusCode::OK, "{name} request succeeds");
        let page: PageResponse = read_json(resp).await;
        assert_eq!(page.language.code, Language::Ja, "{name} hint forwarded");
        assert_eq!(page.image.width, 32, "{name} width preserved");
        assert_eq!(page.image.height, 24, "{name} height preserved");
        assert_eq!(
            page.regions[0].source,
            RegionSource::Tier1,
            "{name} region reports tier1 source"
        );
        assert_eq!(
            page.timings_ms.tier2, 0,
            "{name} tier2 timing is 0 in Tier 1"
        );
    }
}

#[tokio::test]
async fn refuses_missing_or_wrong_bearer_key_with_401() {
    let app = default_router(ServiceLimits::default());
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    for (label, auth) in [
        ("missing", None),
        ("wrong_token", Some("Bearer wrong-token-0123456789abcdef")),
        ("wrong_scheme", Some("Basic dXNlcjpwYXNz")),
    ] {
        let mut builder = Request::builder().method("POST").uri("/v1/ocr/page");
        if let Some(value) = auth {
            builder = builder.header(AUTHORIZATION, value);
        }
        let resp = app
            .clone()
            .oneshot(builder.body(Body::from(png.clone())).expect("build req"))
            .await
            .expect("call");
        assert_eq!(
            resp.status(),
            StatusCode::UNAUTHORIZED,
            "{label} must return 401"
        );
        assert_eq!(
            resp.headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok()),
            Some("Bearer"),
            "{label} must include WWW-Authenticate: Bearer"
        );
    }
}

#[tokio::test]
async fn a_jpeg_past_the_side_limit_is_refused_like_a_png_and_a_broken_one_as_corrupt() {
    let limits = ServiceLimits {
        image: ImageLimits {
            max_side: 1,
            ..ImageLimits::default()
        },
        ..ServiceLimits::default()
    };
    let app = default_router(limits);
    for (format, code) in [
        (ImageFormat::Jpeg, "pixel_cap_exceeded"),
        (ImageFormat::Png, "pixel_cap_exceeded"),
    ] {
        let resp = app
            .clone()
            .oneshot(page_request(Body::from(encode_test_image(format, 2, 1))))
            .await
            .expect("call");
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "a valid 2 x 1 {format:?} past a side limit of 1"
        );
        let err: ErrorBody = read_json(resp).await;
        assert_eq!(err.error.code, code, "{format:?}");
    }

    // A JPEG whose header breaks off after its magic bytes is corrupt.
    let broken = encode_test_image(ImageFormat::Jpeg, 2, 1)[..6].to_vec();
    let resp = default_router(ServiceLimits::default())
        .oneshot(page_request(Body::from(broken)))
        .await
        .expect("call");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "a broken JPEG");
    let err: ErrorBody = read_json(resp).await;
    assert_eq!(err.error.code, "corrupt_image", "a broken JPEG's code");
}

#[tokio::test]
async fn refuses_body_cap_pixel_cap_bomb_bad_magic_and_bad_hint() {
    let limits = ServiceLimits {
        image: ImageLimits {
            max_body_bytes: 512,
            max_pixels: 100_000,
            max_side: 2_000,
        },
        ..ServiceLimits::default()
    };
    let app = default_router(limits);

    // 1. Body cap refusal -> 413.
    let huge_body = vec![0x89_u8; 600];
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page")
                .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                .body(Body::from(huge_body))
                .expect("build req"),
        )
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "oversized body must return 413"
    );

    // 2. Pixel cap decompression bomb (tiny 33-byte PNG declaring 10_000 x 10_000) -> 422.
    let bomb = craft_png_header_bomb(10_000, 10_000);
    assert!(bomb.len() < 100, "bomb payload is tiny");
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page")
                .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                .body(Body::from(bomb))
                .expect("build req"),
        )
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "decompression bomb exceeding pixel cap must be refused with 422 before decode"
    );
    let err: ErrorBody = read_json(resp).await;
    assert_eq!(err.error.code, "pixel_cap_exceeded", "error code matches");

    // 3. Disallowed formats sniffed strictly by magic bytes (even with fake Content-Type) -> 415.
    for (name, bytes) in [
        ("gif", b"GIF89a\x01\x00\x01\x00".as_slice()),
        ("pdf", b"%PDF-1.7\n1 0 obj".as_slice()),
        ("webp", b"RIFF\x00\x00\x00\x00WEBP".as_slice()),
        ("html", b"<!doctype html><html></html>".as_slice()),
    ] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ocr/page")
                    .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                    .header(CONTENT_TYPE, "image/png")
                    .body(Body::from(bytes.to_vec()))
                    .expect("build req"),
            )
            .await
            .expect("call");
        assert_eq!(
            resp.status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "{name} must be refused with 415 regardless of Content-Type"
        );
    }

    // 4. Invalid lang_hint -> 400.
    let png = encode_test_image(ImageFormat::Png, 16, 16);
    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page?lang_hint=klingon")
                .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                .body(Body::from(png))
                .expect("build req"),
        )
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "unknown lang_hint returns 400"
    );
}

#[tokio::test]
async fn runs_one_page_at_a_time_and_returns_429_with_retry_after_when_queue_is_full() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let saw_cancel = Arc::new(AtomicBool::new(false));

    let engine = Arc::new(BlockingFakeEngine {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        active: Arc::clone(&active),
        max_active: Arc::clone(&max_active),
        saw_cancel,
    });
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        max_queue: 1, // 1 executing + 1 queued = 2 total
        page_timeout: Duration::from_secs(5),
        retry_after_secs: 12,
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(engine, key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    let send_one = |router: axum::Router, body: Vec<u8>| async move {
        router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ocr/page")
                    .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                    .body(Body::from(body))
                    .expect("build req"),
            )
            .await
            .expect("call")
    };

    // Request 1 enters execution and blocks at the gate.
    let mut task1 = tokio::spawn(send_one(app.clone(), png.clone()));
    wait_until_started(&started, &mut task1).await;

    // Request 2 takes the single queue slot and waits behind request 1.
    let mut task2 = tokio::spawn(send_one(app.clone(), png.clone()));
    tokio::time::sleep(Duration::from_millis(40)).await;

    // Request 3 sees a full queue and must immediately receive 429 + Retry-After: 12.
    let resp3 = send_one(app.clone(), png).await;
    assert_eq!(
        resp3.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "third concurrent request refused with 429"
    );
    assert_eq!(
        resp3
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        Some("12"),
        "429 response must include Retry-After header"
    );

    // Release request 1, wait for request 2 to enter execution, then release request 2.
    release.notify_one();
    let resp1 = task1.await.expect("task1 join");
    assert_eq!(
        resp1.status(),
        StatusCode::OK,
        "first request completes 200"
    );

    wait_until_started(&started, &mut task2).await;
    release.notify_one();
    let resp2 = task2.await.expect("task2 join");
    assert_eq!(
        resp2.status(),
        StatusCode::OK,
        "queued request completes 200"
    );

    assert_eq!(
        max_active.load(Ordering::SeqCst),
        1,
        "at most one page may execute ONNX inference at a time"
    );
}

#[tokio::test]
async fn enforces_per_page_time_limit_with_504_and_cancels_worker() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(BlockingFakeEngine {
        started: Arc::clone(&started),
        release,
        active: Arc::new(AtomicUsize::new(0)),
        max_active: Arc::new(AtomicUsize::new(0)),
        saw_cancel: Arc::clone(&saw_cancel),
    });
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        page_timeout: Duration::from_millis(80),
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(engine, key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    let resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page")
                .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                .body(Body::from(png))
                .expect("build req"),
        )
        .await
        .expect("call");

    assert_eq!(
        resp.status(),
        StatusCode::GATEWAY_TIMEOUT,
        "slow page must return 504 Gateway Timeout"
    );
    let err: ErrorBody = read_json(resp).await;
    assert_eq!(err.error.code, "page_timeout", "timeout error code matches");

    assert!(
        wait_for_flag(&saw_cancel).await,
        "timeout must signal cancellation to the blocking worker"
    );
}

/// A body that records whether anything ever polled it.
fn tripwire_body() -> (Body, Arc<AtomicBool>) {
    let polled = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&polled);
    let stream = futures_util::stream::once(async move {
        flag.store(true, Ordering::SeqCst);
        Ok::<Bytes, std::io::Error>(Bytes::from_static(b"\x89PNG\r\n\x1a\n"))
    });
    (Body::from_stream(stream), polled)
}

#[tokio::test]
async fn refused_requests_are_answered_before_their_body_is_read() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let engine = Arc::new(BlockingFakeEngine {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        active: Arc::new(AtomicUsize::new(0)),
        max_active: Arc::new(AtomicUsize::new(0)),
        saw_cancel: Arc::new(AtomicBool::new(false)),
    });
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        max_queue: 0,
        page_timeout: Duration::from_secs(5),
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(engine, key, limits));

    let (body, polled) = tripwire_body();
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page")
                .header(AUTHORIZATION, "Bearer wrong-token-0123456789abcdef")
                .body(body)
                .expect("build req"),
        )
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::UNAUTHORIZED,
        "wrong key is refused"
    );
    assert!(
        !polled.load(Ordering::SeqCst),
        "a wrong key never reads the body"
    );

    // One page executes; with no waiting places the next is refused before its upload.
    let png = encode_test_image(ImageFormat::Png, 16, 16);
    let first = app.clone().oneshot(
        Request::builder()
            .method("POST")
            .uri("/v1/ocr/page")
            .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
            .body(Body::from(png))
            .expect("build req"),
    );
    let mut first = tokio::spawn(async move { first.await.expect("call") });
    wait_until_started(&started, &mut first).await;

    let (body, polled) = tripwire_body();
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/ocr/page")
                .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
                .body(body)
                .expect("build req"),
        )
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "full queue is refused"
    );
    assert!(
        resp.headers().get(RETRY_AFTER).is_some(),
        "429 carries Retry-After"
    );
    assert!(
        !polled.load(Ordering::SeqCst),
        "a full queue never reads the body"
    );

    release.notify_one();
    let first = first.await.expect("join");
    assert_eq!(
        first.status(),
        StatusCode::OK,
        "the executing page still completes"
    );
}

fn page_request(body: Body) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/v1/ocr/page")
        .header(AUTHORIZATION, format!("Bearer {TEST_KEY}"))
        .body(body)
        .expect("build req")
}

fn blocking_engine(
    started: &Arc<Notify>,
    release: &Arc<Notify>,
) -> (Arc<BlockingFakeEngine>, Arc<AtomicBool>) {
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let engine = Arc::new(BlockingFakeEngine {
        started: Arc::clone(started),
        release: Arc::clone(release),
        active: Arc::new(AtomicUsize::new(0)),
        max_active: Arc::new(AtomicUsize::new(0)),
        saw_cancel: Arc::clone(&saw_cancel),
    });
    (engine, saw_cancel)
}

/// Lets a blocked fake engine go when the test ends, passed or failed, so the runtime can
/// shut down.
struct ReleaseOnDrop(Arc<Notify>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

/// How long a test waits for the fake engine to start a page or see its cancellation.
const WAIT_LIMIT: Duration = Duration::from_secs(3);

/// Waits until the fake engine starts recognizing the page `request` sent. Fails at once,
/// with the status, if the page is answered before it reaches the engine, and after
/// [`WAIT_LIMIT`] if neither happens.
async fn wait_until_started(started: &Notify, request: &mut JoinHandle<Response>) {
    let outcome = tokio::time::timeout(WAIT_LIMIT, async {
        tokio::select! {
            () = started.notified() => None,
            answered = request => Some(answered.map(|response| response.status())),
        }
    })
    .await
    .expect("the page reaches the engine within the wait limit");
    if let Some(answered) = outcome {
        panic!("the page was answered before it reached the engine: {answered:?}");
    }
}

/// Whether `flag` is raised within [`WAIT_LIMIT`].
async fn wait_for_flag(flag: &AtomicBool) -> bool {
    tokio::time::timeout(WAIT_LIMIT, async {
        while !flag.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test]
async fn a_stalled_upload_gives_its_place_back_when_the_page_time_runs_out() {
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        max_queue: 0,
        page_timeout: Duration::from_millis(300),
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(Arc::new(InstantFakeEngine), key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    // The upload sends its first bytes and then nothing, over a connection kept open.
    let first_bytes = Bytes::copy_from_slice(&png[..64]);
    let stalled = futures_util::StreamExt::chain(
        futures_util::stream::once(async move { Ok::<Bytes, std::io::Error>(first_bytes) }),
        futures_util::stream::pending(),
    );
    let resp = tokio::time::timeout(
        Duration::from_secs(3),
        app.clone()
            .oneshot(page_request(Body::from_stream(stalled))),
    )
    .await
    .expect("a stalled upload is answered within the page's time")
    .expect("call");
    assert_eq!(resp.status(), StatusCode::REQUEST_TIMEOUT, "stalled upload");
    let error: ErrorBody = read_json(resp).await;
    assert_eq!(error.error.code, "body_timeout", "stalled upload's code");

    let resp = app
        .oneshot(page_request(Body::from(png)))
        .await
        .expect("call");
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "the stalled upload gave its only place back"
    );
}

#[tokio::test]
async fn a_dropped_request_cancels_its_recognition() {
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let _release_at_end = ReleaseOnDrop(Arc::clone(&release));
    let (engine, saw_cancel) = blocking_engine(&started, &release);
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        page_timeout: Duration::from_secs(30),
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(engine, key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    // The caller goes away while its page is recognized: the request future is dropped.
    let request = app.oneshot(page_request(Body::from(png)));
    let mut caller = tokio::spawn(async move { request.await.expect("call") });
    wait_until_started(&started, &mut caller).await;
    caller.abort();

    assert!(
        wait_for_flag(&saw_cancel).await,
        "the worker of a dropped request sees its cancellation"
    );
}

#[tokio::test]
async fn every_oversized_body_gets_the_same_json_413() {
    let limits = ServiceLimits {
        image: ImageLimits {
            max_body_bytes: 512,
            ..ImageLimits::default()
        },
        ..ServiceLimits::default()
    };
    let chunked = |size: usize, chunk: usize| {
        let chunks: Vec<Result<Bytes, std::io::Error>> = vec![0_u8; size]
            .chunks(chunk)
            .map(|part| Ok(Bytes::copy_from_slice(part)))
            .collect();
        Body::from_stream(futures_util::stream::iter(chunks))
    };
    let bodies = [
        ("one byte over, length known", Body::from(vec![0_u8; 513])),
        ("1 MiB, length known", Body::from(vec![0_u8; 1 << 20])),
        ("one byte over, in chunks", chunked(513, 100)),
        ("4 KiB in chunks", chunked(4096, 1000)),
        ("crossing inside a chunk", chunked(2048, 2048)),
    ];
    for (name, body) in bodies {
        let resp = default_router(limits)
            .oneshot(page_request(body))
            .await
            .expect("call");
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE, "{name}");
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json"),
            "{name}: a JSON answer"
        );
        let error: ErrorBody = read_json(resp).await;
        assert_eq!(error.error.code, "body_too_large", "{name}");
    }
}

#[tokio::test]
async fn a_page_past_its_time_keeps_its_place_until_its_worker_ends() {
    let released = Arc::new(AtomicBool::new(false));
    let _release_at_end = RaiseOnDrop(Arc::clone(&released));
    let engine = Arc::new(UncancellableFakeEngine {
        released: Arc::clone(&released),
    });
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        max_queue: 0,
        page_timeout: Duration::from_millis(200),
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(engine, key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);

    let first = app
        .clone()
        .oneshot(page_request(Body::from(png.clone())))
        .await
        .expect("call");
    assert_eq!(first.status(), StatusCode::GATEWAY_TIMEOUT, "out of time");

    // Its worker still runs: with no waiting places, the next page is refused before its
    // upload, not admitted to wait for a worker that is not free.
    let (body, polled) = tripwire_body();
    let second = app.clone().oneshot(page_request(body)).await.expect("call");
    assert_eq!(
        second.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "the place is still held"
    );
    assert!(!polled.load(Ordering::SeqCst), "its body is never read");

    // Once the worker ends, its place is free.
    released.store(true, Ordering::SeqCst);
    let freed = tokio::time::timeout(WAIT_LIMIT, async {
        loop {
            let resp = app
                .clone()
                .oneshot(page_request(Body::from(png.clone())))
                .await
                .expect("call");
            if resp.status() == StatusCode::OK {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(freed.is_ok(), "a page is read once the worker has ended");
}

#[tokio::test]
async fn limits_past_what_the_service_can_hold_are_held_to_its_bounds() {
    // A queue past the semaphore's permits, and a page time no deadline can hold: the
    // library holds both to its bounds instead of panicking.
    let key = BearerKey::parse(TEST_KEY).expect("valid key");
    let limits = ServiceLimits {
        max_queue: usize::MAX,
        page_timeout: Duration::MAX,
        ..ServiceLimits::default()
    };
    let app = build_router(AppState::new(Arc::new(InstantFakeEngine), key, limits));
    let png = encode_test_image(ImageFormat::Png, 16, 16);
    let resp = app
        .oneshot(page_request(Body::from(png)))
        .await
        .expect("call");
    assert_eq!(resp.status(), StatusCode::OK, "the page is read");
}

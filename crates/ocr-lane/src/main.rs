//! Binary entrypoint for the self-hosted Tier 1 OCR lane HTTP service.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use clap::Parser;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use fvoci_ocr_lane::auth::BearerKey;
use fvoci_ocr_lane::engine::{EngineConfig, ModelPaths, OnnxEngine};
use fvoci_ocr_lane::http::{
    AppState, DEFAULT_MAX_QUEUE, DEFAULT_PAGE_TIMEOUT, DEFAULT_RETRY_AFTER_SECS, ServiceLimits,
    build_router,
};
use fvoci_ocr_lane::image_guard::{
    DEFAULT_MAX_BODY_BYTES, DEFAULT_MAX_PIXELS, DEFAULT_MAX_SIDE, ImageLimits,
};

/// Command-line flags and environment settings for `fvoci-ocr-lane`.
#[derive(Debug, Parser)]
#[command(name = "fvoci-ocr-lane", about = "Tier 1 scanned-paper OCR HTTP lane")]
struct Cli {
    /// Socket address to listen on.
    #[arg(long, env = "OCR_LANE_BIND", default_value = "0.0.0.0:8090")]
    bind: SocketAddr,

    /// Path to the file holding the bearer API key (required unless `--check-ready`).
    #[arg(long, env = "OCR_LANE_API_KEY_FILE")]
    api_key_file: Option<PathBuf>,

    /// Directory containing `pp-doclayoutv3.onnx`, `det.onnx`, `rec-ko.onnx`, `rec-cjk.onnx`.
    #[arg(long, env = "OCR_LANE_MODELS_DIR", default_value = "/opt/fvoci/models")]
    models_dir: PathBuf,

    /// Path to the pinned `libonnxruntime.so` shared library.
    #[arg(
        long,
        env = "OCR_LANE_ORT_LIB_PATH",
        default_value = "/opt/fvoci/lib/libonnxruntime.so"
    )]
    ort_lib_path: PathBuf,

    /// Intra-op CPU threads per ONNX Runtime session.
    #[arg(long, env = "OCR_LANE_THREADS", default_value_t = 3)]
    threads: usize,

    /// Maximum accepted HTTP request body size in bytes.
    #[arg(long, env = "OCR_LANE_MAX_BODY_BYTES", default_value_t = DEFAULT_MAX_BODY_BYTES)]
    max_body_bytes: usize,

    /// Maximum accepted decoded pixel count (`width * height`).
    #[arg(long, env = "OCR_LANE_MAX_PIXELS", default_value_t = DEFAULT_MAX_PIXELS)]
    max_pixels: u64,

    /// Maximum single image width or height in pixels.
    #[arg(long, env = "OCR_LANE_MAX_SIDE", default_value_t = DEFAULT_MAX_SIDE)]
    max_side: u32,

    /// Maximum queued pages beyond the single executing page.
    #[arg(long, env = "OCR_LANE_MAX_QUEUE", default_value_t = DEFAULT_MAX_QUEUE)]
    max_queue: usize,

    /// Per-page time limit in seconds (queue wait + recognition).
    #[arg(
        long,
        env = "OCR_LANE_PAGE_TIMEOUT_SECS",
        default_value_t = DEFAULT_PAGE_TIMEOUT.as_secs()
    )]
    page_timeout_secs: u64,

    /// `Retry-After` value in seconds returned with 429 responses.
    #[arg(
        long,
        env = "OCR_LANE_RETRY_AFTER_SECS",
        default_value_t = DEFAULT_RETRY_AFTER_SECS
    )]
    retry_after_secs: u64,

    /// Probe `GET /health` on `127.0.0.1:<port>` and exit 0 if healthy (for container HEALTHCHECK).
    #[arg(long)]
    check_ready: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.check_ready {
        return check_ready(cli.bind.port());
    }

    init_tracing();

    let key_path = cli
        .api_key_file
        .as_deref()
        .context("--api-key-file (or OCR_LANE_API_KEY_FILE) is required")?;
    let api_key = BearerKey::from_file(key_path)
        .with_context(|| format!("loading bearer key from {}", key_path.display()))?;

    let models = ModelPaths::in_dir(&cli.models_dir);
    let engine_cfg = EngineConfig {
        intra_threads: cli.threads.max(1),
        ..EngineConfig::default()
    };

    tracing::info!(
        models_dir = %cli.models_dir.display(),
        ort_lib = %cli.ort_lib_path.display(),
        threads = engine_cfg.intra_threads,
        "loading ONNX OCR models"
    );
    let engine = OnnxEngine::load(&cli.ort_lib_path, &models, engine_cfg)?;

    let limits = ServiceLimits {
        image: ImageLimits {
            max_body_bytes: cli.max_body_bytes,
            max_pixels: cli.max_pixels,
            max_side: cli.max_side,
        },
        max_queue: cli.max_queue,
        page_timeout: Duration::from_secs(cli.page_timeout_secs.max(1)),
        retry_after_secs: cli.retry_after_secs.max(1),
    };

    let state = AppState::new(Arc::new(engine), api_key, limits);
    let router = build_router(state);
    let listener = TcpListener::bind(cli.bind)
        .await
        .with_context(|| format!("binding HTTP listener on {}", cli.bind))?;

    tracing::info!(bind = %cli.bind, "fvoci-ocr-lane listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("HTTP server exited with error")
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(filter)
        .init();
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %error, "failed to listen for ctrl-c");
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(error) => {
                tracing::warn!(error = %error, "failed to install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

/// Minimal HTTP/1.1 probe against `127.0.0.1:<port>/health` for container `HEALTHCHECK`.
fn check_ready(port: u16) -> Result<()> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let timeout = Duration::from_secs(3);
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).with_context(|| format!("connecting {addr}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut buf = [0_u8; 512];
    let n = stream.read(&mut buf)?;
    let head = std::str::from_utf8(&buf[..n]).context("non-UTF-8 health response")?;
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        return Ok(());
    }
    bail!(
        "health check returned unexpected status: {}",
        head.lines().next().unwrap_or("")
    )
}

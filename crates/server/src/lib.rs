//! The fvoci board server.
//!
//! The `/api/v1` REST API, the `/ws` websocket, and the static web app, backed by
//! PostgreSQL 17 or later.

mod ai;
pub mod api;
pub mod app;
pub mod auth;
mod base_path;
pub mod client_address;
pub mod collab;
pub mod collab_worker;
pub mod config;
pub mod connection;
pub mod egress;
pub mod error;
mod error_response;
pub mod file_text;
mod geo;
mod housekeeping;
mod http_credentials;
pub mod metrics;
mod metrics_listener;
pub mod permissions;
pub mod problems;
pub mod realtime;
mod request_log;
mod request_metrics;
mod router;
pub mod scheduler;
pub mod search;
pub mod storage;
mod tls;
pub mod web;
pub mod webhook;
mod ws;

#[cfg(unix)]
mod admin_socket;

#[cfg(not(unix))]
#[path = "admin_socket_unsupported.rs"]
mod admin_socket;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use tokio_util::sync::CancellationToken;

pub use crate::base_path::checked_base_path;
pub use crate::housekeeping::keep_house;
pub use crate::request_log::Peer;
pub use crate::tls::TlsFiles;

use crate::admin_socket::AdminSocket;
use crate::app::App;
use crate::config::Configuration;
use crate::connection::{BreakableListener, Connection};
use crate::storage::{FileBackend, S3Files};
use crate::tls::TlsListener;
use crate::web::WebRoot;

/// The environment variable that names a path prefix under which everything is served.
pub const BASE_PATH_ENV: &str = "FVOCI_BASE_PATH";

/// How long shutdown waits for requests that are still being answered.
const CONNECTION_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// How long shutdown waits for the connections of the database to be given back.
const STORE_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long shutdown waits for notifications that are still being sent.
const BACKGROUND_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// A server that is set up and ready to accept connections.
#[derive(Debug)]
pub struct Server {
    app: App,
    /// The web app's files and how they are served.
    web: Arc<WebRoot>,
    base_path: String,
    tls_files: TlsFiles,
    /// The listener of the metrics, if `metrics_address` is set.
    metrics_listener: Option<tokio::net::TcpListener>,
    /// The lock of the server of the database, held from the start to the shutdown.
    lock: Option<app::HeldLock>,
}

impl Server {
    /// Connects to the database and the file storage and prepares the application.
    ///
    /// `base_path` is a path prefix, such as `/boards`, under which everything is served;
    /// empty for none.
    ///
    /// # Errors
    ///
    /// Returns an error if the configuration asks for something unsupported, the
    /// database or the file storage cannot be set up, another process holds the lock of
    /// the server of the database for longer than `server_lock_wait_seconds`, or the
    /// metrics listener cannot listen at `metrics_address`.
    pub async fn new(config: Configuration, base_path: &str) -> anyhow::Result<Self> {
        let (settings, warnings) = config.check()?;
        for warning in warnings {
            tracing::warn!("{warning}");
        }
        // Held across the waits below as the pointer alone: the future stays small.
        let settings = Box::new(settings);
        let config = settings.config();
        let base_path = checked_base_path(base_path)?;
        let store = app::open_store(&settings).await?;
        // Before anything is changed or cleaned up: what is left over is nobody's only
        // if no other process serves the database.
        let server_lock = app::take_server_lock(&store, config).await?;
        let store = app::prepare_store(store).await?;
        let files = FileBackend::from_config(config).context("cannot open the file storage")?;
        // Held across the waits below as the pointer alone: the future stays small.
        let web = Arc::new(
            WebRoot::new(&config.web_app_path, &config.server_url)
                .with_security_contact(config.security_contact()?)
                .with_upload_origin(files.multipart().and_then(S3Files::upload_origin))
                .with_map_origin(settings.map_tiles().connect_origin().map(str::to_owned)),
        );
        let app = App::new(*settings, store, files)?;
        // Before the slow work below: an address that is taken is reported at once.
        let metrics_listener = match app.config().metrics_listen_address()? {
            Some(address) => {
                let reach = if app.config().listen_loopback_only {
                    metrics_listener::Reach::LoopbackOnly
                } else {
                    metrics_listener::Reach::Any
                };
                Some(metrics_listener::bind(&address, reach).await?)
            }
            None => None,
        };
        let server_lock = app.hold_server_lock(server_lock);
        // Before any request: what is left over from a run that stopped is nobody's.
        housekeeping::clean_up_uploads(&app).await;
        // Warm the Korean analyzer dictionary and recover interrupted collab docs in background.
        #[expect(clippy::disallowed_methods, reason = "startup cross-org recovery")]
        let everyone = app.housekeeping();
        app.spawn_background(async move {
            app::ready_papers(&everyone).await;
            everyone.collab().recover(&everyone).await;
        });
        #[expect(clippy::disallowed_methods, reason = "startup temp sweep")]
        let swept = app.housekeeping().sweep_temporary_files().await;
        match swept {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "removed left-over temporary files"),
            Err(error) => tracing::error!(%error, "unable to sweep the temporary files"),
        }
        if !app.config().skip_template_init {
            app.stock_templates_at_start()
                .await
                .context("unable to initialize templates")?;
        }
        Ok(Self {
            app,
            web,
            base_path: base_path.to_owned(),
            tls_files: TlsFiles::default(),
            metrics_listener,
            lock: Some(server_lock),
        })
    }

    /// Reads the certificate and the key for `serve_https` from these files instead of
    /// `./cert/cert.pem` and `./cert/key.pem`.
    #[must_use]
    pub fn with_tls_files(mut self, tls_files: TlsFiles) -> Self {
        self.tls_files = tls_files;
        self
    }

    /// The address the metrics are served at; `None` if `metrics_address` is empty,
    /// and nothing listens for them.
    pub fn metrics_address(&self) -> Option<SocketAddr> {
        self.metrics_listener
            .as_ref()
            .and_then(|listener| listener.local_addr().ok())
    }

    /// The application state.
    pub fn app(&self) -> &App {
        &self.app
    }

    /// Serves connections from `listener` until `shutdown` completes, then waits for
    /// notifications in flight and closes the database.
    ///
    /// Connections are served over TLS if the configuration has `serve_https`. While serving,
    /// the administration socket is open if the configuration has `serve_admin_socket`,
    /// the metrics are served, over plain HTTP, if it has `metrics_address`, and once
    /// at the start and then every hour the sessions that have ended are deleted and
    /// the trash is purged of what has been in it for too long.
    ///
    /// # Errors
    ///
    /// Returns an error, before any connection is accepted, if `serve_https` is set and the
    /// certificate or the key is missing or cannot be used, or the administration socket
    /// cannot be opened. Returns an error if accepting connections fails.
    pub async fn serve(
        mut self,
        listener: tokio::net::TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> anyhow::Result<()> {
        let metrics_listener = self.metrics_listener.take();
        let result = self.run(listener, metrics_listener, shutdown).await;
        self.shutdown().await;
        result
    }

    /// Runs the server lifecycle between startup and shutdown.
    async fn run(
        &self,
        listener: tokio::net::TcpListener,
        metrics_listener: Option<tokio::net::TcpListener>,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> anyhow::Result<()> {
        let tls = self.tls_config()?;
        let address = listener
            .local_addr()
            .context("reading the listener's address")?;
        let admin_socket = self.start_admin_socket()?;
        let clean_up = housekeeping::start_session_clean_up(&self.app);
        let purge = housekeeping::start_trash_purge(&self.app);
        let uploads = housekeeping::start_upload_clean_up(&self.app);
        let restock = app::start_template_restock(&self.app);
        let telling = app::start_notification_upkeep(&self.app);
        let stop = CancellationToken::new();
        let posting = app::start_webhook_upkeep(&self.app, &stop);
        let papers = app::start_paper_ingest_upkeep(self.app.clone(), stop.clone());
        let indexing = search::start_upkeep(&self.app);
        let mail_upkeep = app::start_mail_upkeep(&self.app);

        let service = self
            .router()
            .into_make_service_with_connect_info::<Connection>();
        // When the connections have to be closed by, once the server stops: one
        // deadline for the API's listener and the metrics listener together.
        let drain_by = std::sync::OnceLock::new();
        let drain_deadline =
            || *drain_by.get_or_init(|| tokio::time::Instant::now() + CONNECTION_DRAIN_TIMEOUT);
        let metrics_serving = metrics_listener
            .map(|listener| spawn_metrics_server(listener, &self.app, stop.clone()));
        let stopped = stop.clone().cancelled_owned();
        let serving = async move {
            if let Some(tls) = tls {
                tracing::info!(%address, "https server started");
                axum::serve(BreakableListener(TlsListener::new(listener, tls)), service)
                    .with_graceful_shutdown(stopped)
                    .await
            } else {
                tracing::info!(%address, "http server started");
                axum::serve(BreakableListener(listener), service)
                    .with_graceful_shutdown(stopped)
                    .await
            }
        };
        tokio::pin!(serving);
        let lost = self.app.server_lock_lost();
        tokio::pin!(lost);
        let served = tokio::select! {
            served = &mut serving => served,
            () = &mut lost => {
                stop.cancel();
                tokio::time::timeout_at(drain_deadline(), &mut serving)
                    .await
                    .unwrap_or(Ok(()))
                    .and(Err(std::io::Error::other("the lock of the server was lost")))
            }
            () = shutdown => {
                stop.cancel();
                // Requests under way may finish, but a client that stalls must not hold
                // the server. A scrape of the metrics drains in the same time.
                tokio::time::timeout_at(drain_deadline(), &mut serving)
                    .await
                    .unwrap_or_else(|_| {
                        tracing::warn!("connections still open after the drain timeout; closing them");
                        Ok(())
                    })
            }
        };
        // Also when serving failed, without a shutdown.
        stop.cancel();
        if let Some(mut metrics_serving) = metrics_serving
            && tokio::time::timeout_at(drain_deadline(), &mut metrics_serving)
                .await
                .is_err()
        {
            tracing::warn!("a metrics scrape still open after the drain timeout; closing it");
            metrics_serving.abort();
        }
        tracing::info!("the server stopped accepting connections");

        if let Some(admin_socket) = admin_socket {
            admin_socket.stop().await;
        }
        for upkeep in [clean_up, purge, uploads, restock, indexing] {
            upkeep.cancel().await;
        }
        for upkeep in [telling, posting, Some(papers)].into_iter().flatten() {
            upkeep.cancel().await;
        }
        mail_upkeep.cancel().await;
        served.context("serving HTTP")
    }

    /// The TLS settings to serve with, or `None` to serve plain HTTP.
    ///
    /// With `serve_https` enabled, a missing certificate or key is a startup error so an
    /// operator who asked for TLS never silently serves sessions and passwords in plain HTTP.
    fn tls_config(&self) -> anyhow::Result<Option<tls::ServerConfig>> {
        if !self.app.config().serve_https {
            return Ok(None);
        }
        let missing = self.tls_files.missing();
        if !missing.is_empty() {
            let missing: Vec<String> = missing
                .iter()
                .map(|path| path.display().to_string())
                .collect();
            bail!(
                "serve_https is set, but there is no file {}; provide the certificate and the key, \
                 or turn serve_https off to serve plain HTTP",
                missing.join(" and no file ")
            );
        }
        Ok(Some(self.tls_files.load(self.app.settings().client_log())?))
    }

    /// Opens the administration socket if the configuration asks for it.
    fn start_admin_socket(&self) -> anyhow::Result<Option<AdminSocket>> {
        let config = self.app.config();
        if !config.serve_admin_socket {
            return Ok(None);
        }
        let path = std::path::Path::new(&config.admin_socket_path);
        AdminSocket::start(path, self.admin_router())
            .with_context(|| format!("opening the administration socket {}", path.display()))
            .map(Some)
    }

    /// Waits for notifications in flight, closes the database, and lets the lock of the
    /// server go once no connection of the database is out.
    pub async fn shutdown(mut self) {
        // Websocket connections are not part of the HTTP server's own connections once
        // they are upgraded; they end here.
        self.app.ws().shutdown();
        // The bodies of the documents being edited are written before the background
        // work is waited for, which tells of them.
        self.app.collab().end(&self.app).await;
        if !self
            .app
            .finish_background(BACKGROUND_SHUTDOWN_TIMEOUT)
            .await
        {
            tracing::warn!("background notifications did not finish before shutdown");
        }
        if let Some(server_lock) = self.lock.take() {
            server_lock
                .close_store_and_release(STORE_CLOSE_TIMEOUT)
                .await;
        } else {
            self.app.close().await;
        }
        tracing::info!("server shut down");
    }
}

/// Serves the metrics from `listener` until `stop` is cancelled, in a task of its own.
/// Plain HTTP, whatever `serve_https` says, and without the request log: a scrape every few
/// seconds would fill it.
fn spawn_metrics_server(
    listener: tokio::net::TcpListener,
    app: &App,
    stop: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let router = metrics_listener::router(app.clone());
    if let Ok(address) = listener.local_addr() {
        tracing::info!(%address, "metrics server started");
    }
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, router)
            .with_graceful_shutdown(stop.cancelled_owned())
            .await
        {
            tracing::error!(%error, "the metrics server stopped");
        }
    })
}

//! How an [`App`] is put together from a checked configuration, its store and its
//! files.

use std::sync::Arc;

use anyhow::Context as _;
use fvoci_store::{Store, Tenant};
use tokio_util::task::TaskTracker;

use super::automations;
use super::reach::Reach;
use super::{
    App, Audience, FormSubmissions, Inner, SharedReads, file_leases, file_versions, mail,
    mail_events, reactions, readiness, request_wall, server_lock, slots, store_metrics,
    template_stock, upload_limits,
};
use crate::auth::Authenticator;
use crate::auth::hash_queue::HashQueue;
use crate::auth::limiter::{Limits, LoginLimiter};
use crate::auth::oidc::dns_txt::TxtResolver;
use crate::auth::oidc::fetch::Fetcher;
use crate::collab::Collab;
use crate::config::{Configuration, Settings};
use crate::egress::Addresses;
use crate::realtime::Hub;
use crate::search::Search;
use crate::storage::{BasemapStore, FileBackend};
use crate::webhook::WebhookClient;

impl App {
    /// Assembles the application state of a configuration that was checked.
    ///
    /// # Errors
    ///
    /// Returns an error if webhooks are configured and their HTTP client cannot be set
    /// up, or if `metrics_address` is no address.
    pub fn new(settings: Settings, store: Store, files: FileBackend) -> anyhow::Result<Self> {
        let config = settings.config();
        let metrics = store_metrics::set_up(config, &store)?;
        Self::configure_store(&store, &settings);
        // The authenticator reads what is no organization's (sessions), and asks the
        // directory whose a shared board is: it is given no organization to reach.
        let unscoped_store = store.scoped(Tenant::Unset);
        let auth = Authenticator::new(unscoped_store.clone(), &settings);
        let request_wall =
            request_wall::RequestWall::new(unscoped_store, auth.cached_reads_max_age().clone());
        let login_limiter =
            LoginLimiter::new(Limits::from_config(config)).with_metrics(metrics.clone());
        let password_work = Self::build_password_work(config);
        let ws = Hub::new(
            Audience::new(store.clone()),
            auth.clone(),
            settings.websocket_ping(),
            metrics.clone(),
        );
        let files = files.measured(metrics.clone());
        let (webhooks, oidc, reader, bookmarks) = Self::outbound_clients(config)?;
        let upload_concurrency = upload_limits::UploadConcurrency::new(config.uploads);
        let slots = |c: u32| slots::Slots::new(usize::try_from(c).unwrap_or(usize::MAX));
        let collab = Collab::with_metrics(&config.collab, &metrics)
            .context("unable to find the executable to start the collab workers from")?;
        let search = Search::from_config(&config.search)
            .context("unable to set up the embedding service of the search")?;
        let assistant = crate::ai::Assistant::new(config.ai.service()?)
            .context("unable to set up the AI assistant")?;
        let geo = crate::geo::GeoProxy::new(config.geo.service()?)
            .context("unable to set up the Google Maps geo proxy")?;
        let accounting = Self::build_accounting(config)?;
        let basemap = BasemapStore::from_plan(settings.map_tiles())
            .context("unable to initialize the basemap tiles storage")?;
        let (mail_events, mail) = Self::build_mailer(&settings, &store, &metrics)?;
        let dav_token_limits = crate::auth::api_token::TokenLimits::new(
            (config.login_address_attempts_per_minute > 0)
                .then_some(config.login_address_attempts_per_minute),
        );
        Ok(Self {
            store,
            ws,
            reach: Reach::everything(),
            inner: Arc::new(Inner {
                reset_limiter: LoginLimiter::new(Limits::from_config(config)),
                mail,
                mail_events,
                readers: Self::build_readers(config)?,
                paper_http: super::paper_remote::build_paper_http_client(Addresses::PublicOnly)?,
                auth,
                login_limiter,
                password_work,
                files,
                webhooks,
                posting_webhooks: tokio::sync::Mutex::new(()),
                oidc,
                dns_txt: TxtResolver::new(),
                metrics,
                background: TaskTracker::new(),
                default_category: tokio::sync::Mutex::new(()),
                opening_upload: tokio::sync::Mutex::new(()),
                telling: tokio::sync::Mutex::new(()),
                telling_reactions: reactions::TellingTurns::default(),
                upload_concurrency,
                file_version_diffs: Arc::new(tokio::sync::Semaphore::new(
                    file_versions::MAX_CONCURRENT_FILE_VERSION_DIFFS,
                )),
                readiness: readiness::Kept::default(),
                template_stock: template_stock::TemplateStock::default(),
                exports: slots(config.max_concurrent_exports),
                imports: slots(config.max_concurrent_imports),
                collab,
                server_lock: server_lock::Holder::default(),
                shared_reads: SharedReads::default(),
                form_submissions: FormSubmissions::default(),
                personal_exports: super::personal_export::PersonalExportLimiter::default(),
                feedback_limiter: super::feedback::FeedbackLimiter::default(),
                plans: super::plans::PlanCache::default(),
                request_wall,
                file_leases: file_leases::FileLeases::default(),
                search,
                assistant,
                geo,
                accounting,
                reader,
                bookmarks,
                basemap,
                dav_vault: super::dav_vault::VaultRuntime::default(),
                dav_token_limits,
                settings,
                paper_upkeep: super::paper_ingest::Upkeep::default(),
                #[cfg(feature = "test-util")]
                paper_remote_tests: super::paper_remote::RemoteTests::default(),
                #[cfg(feature = "test-util")]
                schedule_now_millis: std::sync::Mutex::default(),
            }),
        })
    }

    /// Process-wide in-memory runtime for `/dav/vault/**` locks, scratch quarantine,
    /// empty Wiki directories, and `PUT` path aliases.
    #[must_use]
    pub(crate) fn dav_vault_runtime(&self) -> &super::dav_vault::VaultRuntime {
        &self.inner.dav_vault
    }

    /// The readers of PDFs and of Anki decks, whose children share one budget of memory
    /// (`reader_memory_*`): each child's address space is reserved from it before it is
    /// started, so that the children's limits, summed, fit the server's memory.
    fn build_readers(config: &Configuration) -> anyhow::Result<ChildReaders> {
        let settings = config.readers;
        let memory = fvoci_anki_collection::memory_of_this_host(
            std::num::NonZeroU64::new(settings.reader_memory_bytes),
            settings.reader_memory_headroom_bytes,
        );
        let largest = fvoci_anki_collection::Limits::default()
            .address_space_bytes
            .get()
            .max(fvoci_pdf_text::Limits::default().address_space_bytes.get());
        say_what_the_children_take(
            memory.bytes(),
            memory.children_of(largest),
            largest,
            &format!("{:?}", memory.source()),
        );
        let (command, children) = Self::anki_reader_of(config)?;
        Ok(ChildReaders {
            pdf: Self::build_pdf_extractor(config)?.with_memory(memory.clone()),
            anki: fvoci_anki_collection::Reader::new(command, children, memory)
                .context("unable to start the thread of the Anki deck reader's children")?,
        })
    }

    fn build_pdf_extractor(config: &Configuration) -> anyhow::Result<fvoci_pdf_text::Extractor> {
        let cmd = match &config.collab.worker_command {
            Some(w) => fvoci_pdf_text::ChildCommand::of_executable(w.program.clone()),
            None => fvoci_pdf_text::ChildCommand::this_executable()
                .context("unable to find the executable to start the PDF text extractor from")?,
        };
        Ok(fvoci_pdf_text::Extractor::new(
            cmd,
            fvoci_pdf_text::Limits::default(),
        ))
    }

    /// The child of the reader of Anki decks, the server's own executable (the test
    /// worker in the tests), and how many of them at once: half as many as the host has
    /// cores.
    fn anki_reader_of(
        config: &Configuration,
    ) -> anyhow::Result<(fvoci_anki_collection::ChildCommand, std::num::NonZeroUsize)> {
        let command = match &config.collab.worker_command {
            Some(w) => fvoci_anki_collection::ChildCommand::of_executable(w.program.clone()),
            None => fvoci_anki_collection::ChildCommand::this_executable()
                .context("unable to find the executable to start the Anki deck reader from")?,
        };
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let children =
            std::num::NonZeroUsize::new(cores / 2).unwrap_or(std::num::NonZeroUsize::MIN);
        Ok((command, children))
    }

    /// Hands the store what the configuration sets of it: how many versions of a
    /// comment, a body and a file it keeps, whether plans bound the organizations, and
    /// the gate by which writes of cards run the rules of their boards, each with its
    /// owner's rights (a store opened before, in a test, keeps the gate it was given).
    fn configure_store(store: &Store, settings: &Settings) {
        let config = settings.config();
        store.set_comment_versions_kept(config.max_comment_versions);
        store.set_body_versions_kept(config.collab.collab_body_versions);
        store.set_body_versions_max_bytes(config.collab.body_versions_max_bytes);
        store.set_file_versions_kept(config.max_file_versions);
        store.set_entitlement_mode(settings.entitlements());
        store.run_automations(automations::GATE);
    }

    fn build_password_work(config: &Configuration) -> HashQueue {
        HashQueue::new(
            usize::try_from(config.password_hash_concurrency).unwrap_or(usize::MAX),
            usize::try_from(config.password_hash_queue).unwrap_or(usize::MAX),
            std::time::Duration::from_secs(config.password_hash_queue_seconds),
        )
    }

    fn build_accounting(
        config: &Configuration,
    ) -> anyhow::Result<Option<super::accounting_data::AccountingBridge>> {
        config
            .accounting_data
            .service()?
            .map(super::accounting_data::AccountingBridge::new)
            .transpose()
            .context("unable to set up the accounting data service's client")
    }

    fn build_mailer(
        settings: &Settings,
        store: &Store,
        metrics: &crate::metrics::Metrics,
    ) -> anyhow::Result<(mail_events::MailEvents, mail::Mailer)> {
        let config = settings.config();
        let mail_events = mail_events::MailEvents::new(config)?;
        let mail = mail::Mailer::new(
            &config.smtp,
            &config.mail,
            settings.server_url().as_str(),
            metrics.clone(),
            config.secret_key.as_ref(),
        )?
        .suppressing(mail_events.digests(), store);
        Ok((mail_events, mail))
    }

    fn outbound_clients(
        config: &Configuration,
    ) -> anyhow::Result<(
        WebhookClient,
        Fetcher,
        super::reader::ReaderClient,
        super::bookmarks::BookmarkClient,
    )> {
        let addresses = |any| {
            if any {
                Addresses::Any
            } else {
                Addresses::PublicOnly
            }
        };
        let webhooks = WebhookClient::new(
            addresses(config.webhooks.webhook_allow_private_addresses),
            config.webhooks.timeout(),
        )
        .context("unable to set up the webhook client")?;
        let oidc = Fetcher::new(
            addresses(config.oidc_allow_private_addresses),
            &config.oidc_trusted_roots()?,
        )
        .context("unable to set up the client of the providers")?;
        let reader_addr = addresses(config.webhooks.reader_allow_private_addresses);
        let reader = super::reader::ReaderClient::new(reader_addr)
            .context("unable to set up the client of the reader")?;
        let bookmarks = super::bookmarks::BookmarkClient::new(reader_addr)
            .context("unable to set up the bookmark unfurl client")?;
        Ok((webhooks, oidc, reader, bookmarks))
    }

    /// Waits for the turn to create a user's default category.
    pub(crate) async fn default_category_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.default_category.lock().await
    }

    /// Waits for the turn to check pending-upload limits and open a new upload session.
    pub(crate) async fn opening_upload_turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.inner.opening_upload.lock().await
    }

    /// Per-IP rate limits on failed WebDAV device token guesses.
    pub(crate) fn dav_token_limits(&self) -> &crate::auth::api_token::TokenLimits {
        &self.inner.dav_token_limits
    }

    /// Bounded large-upload concurrency slots and in-flight S3 part semaphore.
    pub(crate) fn upload_concurrency(&self) -> &super::upload_limits::UploadConcurrency {
        &self.inner.upload_concurrency
    }
}

/// The readers of members' files, each in confined children of its own: the text of
/// PDFs, and the collections of Anki decks.
#[derive(Debug)]
pub(super) struct ChildReaders {
    pub(super) pdf: fvoci_pdf_text::Extractor,
    pub(super) anki: fvoci_anki_collection::Reader,
}

/// Says once what memory the readers' children take together (`budget`, read from
/// `source`) and how many of the largest (`child_bytes`) it holds; as an error, that
/// none fits, and every file of the readers is refused.
fn say_what_the_children_take(
    budget: Option<u64>,
    children: Option<u64>,
    child_bytes: u64,
    source: &str,
) {
    let Some(bytes) = budget else {
        tracing::info!(
            "the readers' children are admitted by their number alone: no memory is known"
        );
        return;
    };
    let children = children.unwrap_or(0);
    if children == 0 {
        tracing::error!(
            budget_bytes = bytes,
            child_bytes,
            source,
            "no reader's child fits in the memory the readers may take: every PDF and Anki deck is refused; lower reader_memory_headroom_bytes or raise the container's memory"
        );
    } else {
        tracing::info!(
            budget_bytes = bytes,
            children,
            source,
            "the memory the readers' children take together"
        );
    }
}

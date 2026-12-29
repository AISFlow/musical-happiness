//! The in-process test server and HTTP/WebSocket client harness for API tests.
#![allow(
    dead_code,
    reason = "a shared helper module; each test module uses a different part of it"
)]

#[path = "common/requests.rs"]
mod requests;
#[path = "common/response.rs"]
mod response;

use std::path::{Path, PathBuf};
use std::time::Duration;

use fvoci_model::PublicLinkChange;
use fvoci_model::{Container, ContainerVisibility, RegisterRequest, User, Workspace, new_id};
use fvoci_server::app::App;
use fvoci_server::collab::worker::WorkerCommand;
use fvoci_server::config::Configuration;
use fvoci_server::config::collab::CollabSettings;
use fvoci_server::config::webhooks::WebhookSettings;
use fvoci_server::realtime::Hub;
use fvoci_server::{Server, TlsFiles};
use fvoci_store::Store;
use fvoci_store::testing::{Administrator, TestDatabase};
use reqwest::Method;
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub(crate) use response::ApiResponse;

/// A websocket connection to a test server.
pub(crate) type WebSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Waits until the server has carried out what `socket` sent before, and returns the
/// frames that came meanwhile (the websocket's own Ping and Pong apart).
///
/// The Pong to a Ping says that the server read what was sent before the Ping, not
/// that it did it: a connection reads on while it carries a command out. The hub says
/// the rest ([`Hub::carried_out`]), for every connection: one that another seam of the
/// tests holds keeps this waiting.
///
/// # Panics
///
/// Panics if the connection ends first, or the server is not done in ten seconds.
pub(crate) async fn carried_out(hub: &Hub, socket: &mut WebSocket) -> Vec<Message> {
    use futures_util::{SinkExt as _, StreamExt as _};

    let carried_out = async {
        socket
            .send(Message::Ping(vec![7].into()))
            .await
            .expect("the Ping is sent");
        let mut came = Vec::new();
        loop {
            let frame = socket
                .next()
                .await
                .expect("the connection stays open")
                .expect("a websocket frame");
            match frame {
                Message::Pong(_) => break,
                Message::Ping(_) => {}
                frame => came.push(frame),
            }
        }
        hub.carried_out().await;
        came
    };
    tokio::time::timeout(Duration::from_secs(10), carried_out)
        .await
        .expect("the server carried out what the connection sent")
}

pub(crate) const USER1_USERNAME: &str = "user1";
pub(crate) const USER2_USERNAME: &str = "user2";
pub(crate) const PASSWORD: &str = "Pa$$word1";
/// The name of the organization the first user of a test server starts.
pub(crate) const ORG_NAME: &str = "The Firm";
/// The root workspace of every test server: the oldest workspace, the one the server would have
/// made at its first start. The harness makes it before the server starts, so that
/// tests can name it.
pub(crate) const ROOT_WORKSPACE_ID: &str = "00000000-0000-7000-8000-000000000000";
/// A second workspace, the one most tests make their boards in.
pub(crate) const TEST_WORKSPACE_ID: &str = "00000000-0000-7000-8000-000000000001";
/// A third workspace of the organization, which nobody is let into: a workspace that is
/// there and hidden from every user of a test.
pub(crate) const HIDDEN_WORKSPACE_ID: &str = "00000000-0000-7000-8000-000000000002";
/// The path of the root workspace, `/w/{ROOT_WORKSPACE_ID}`: what is of it is under it.
pub(crate) const ROOT_WS: &str = "/w/00000000-0000-7000-8000-000000000000";
/// The path of the test workspace, `/w/{TEST_WORKSPACE_ID}`.
pub(crate) const TEST_WS: &str = "/w/00000000-0000-7000-8000-000000000001";
/// The identifier of nothing: well-formed, and never given to anything.
pub(crate) const UNKNOWN_ID: &str = "00000000-0000-7000-8000-00000000dead";

/// The path of a board or a wiki, under its own workspace.
pub(crate) fn container_path(container: &Container) -> String {
    format!("/w/{}/containers/{}", container.workspace_id, container.id)
}

/// A running server with a database and directories of its own.
pub(crate) struct TestServer {
    /// The application state, for arranging and inspecting what the API has no route for.
    pub(crate) app: App,
    pub(crate) base_url: String,
    /// Where the metrics are served, if the server keeps them.
    pub(crate) metrics_address: Option<std::net::SocketAddr>,
    /// The first client; `user1` after [`TestServer::init_basic`].
    pub(crate) client: Client,
    /// The second client; `user2` after [`TestServer::init_basic`].
    pub(crate) client2: Client,
    /// The identifier of the stranger, once there is one.
    stranger: tokio::sync::OnceCell<String>,
    shutdown: oneshot::Sender<()>,
    serving: tokio::task::JoinHandle<anyhow::Result<()>>,
    database: TestDatabase,
    directory: PathBuf,
    /// What the server was started with, for a start again on the same database (which
    /// a test may change before).
    /// Boxed: the futures of the tests hold the server.
    pub(crate) config: Box<Configuration>,
    base_path: String,
}

/// As whom a test server connects to PostgreSQL.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum DatabaseRole {
    /// The role of the tests, which the wall between organizations holds.
    #[default]
    HeldByTheWall,
    /// A superuser, whom no policy holds.
    Superuser,
    /// The role of the tests, using tables that another role owns and brought up to
    /// date before the server starts.
    ApartFromTheAdministrator(Administrator),
}

/// What is in the database of a test server when it starts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Database {
    /// The organization of the tests with its two workspaces, under the identifiers the
    /// tests name them by.
    #[default]
    Seeded,
    /// Nothing: as a server finds it at its first start.
    Empty,
}

/// The database of a test server, as `role` connects to it.
async fn test_database(role: DatabaseRole) -> TestDatabase {
    match role {
        DatabaseRole::HeldByTheWall => TestDatabase::create().await,
        DatabaseRole::Superuser => TestDatabase::create_as_superuser().await,
        DatabaseRole::ApartFromTheAdministrator(administrator) => {
            let database = TestDatabase::create_administered_apart(administrator).await;
            Store::connect(database.administrator_database_connection())
                .await
                .expect("the owner brings the schema up to date")
                .close()
                .await;
            database
        }
    }
}

type ConfigChange = Box<dyn FnOnce(&mut Configuration)>;
#[derive(Default)]
pub(crate) struct Setup {
    /// Whether `user1` is registered and signed in on both clients at the start.
    one_user: bool,
    allow_public_links: bool,
    base_path: String,
    configure: Vec<ConfigChange>,
    admin_socket: Option<PathBuf>,
    smtp: Option<fvoci_server::config::smtp::SmtpSettings>,
    mail: Option<fvoci_server::config::mail::MailSettings>,
    mail_events: Option<fvoci_server::config::mail_events::MailEventSettings>,
    search: Option<fvoci_server::config::search::SearchSettings>,
    ai: Option<fvoci_server::config::ai::AiSettings>,
    geo: Option<fvoci_server::config::geo::GeoSettings>,
    s3: Option<fvoci_server::config::S3Config>,
    tls_files: Option<TlsFiles>,
    database_role: DatabaseRole,
    database: Database,
    /// Whether the built-in templates are imported at startup. Off by default so a
    /// server starts quickly.
    with_templates: bool,
    /// `metrics_address`.
    metrics_at: Option<String>,
    /// Certificates the client of the providers trusts besides the system's.
    oidc_roots: Vec<Vec<u8>>,
    /// The port the server listens on at 127.0.0.1; 0 for any free one.
    listen_port: u16,
}

impl Setup {
    /// `SetupTestHelper`: native authentication, no users yet.
    pub(crate) fn native() -> Self {
        Self::default()
    }

    /// One user, `user1`, registered and signed in on both clients: for tests that are
    /// about what a user does and not about who may do it.
    pub(crate) fn one_user() -> Self {
        Self {
            one_user: true,
            ..Self::default()
        }
    }

    /// `SetupTestHelperLocalMode`: native authentication with public sharing turned on.
    pub(crate) fn local_mode() -> Self {
        Self {
            allow_public_links: true,
            ..Self::default()
        }
    }

    /// Connects to PostgreSQL as a superuser: for the tests of what the server makes
    /// of a role that the wall between organizations does not hold.
    pub(crate) fn connecting_as_superuser(mut self) -> Self {
        self.database_role = DatabaseRole::Superuser;
        self
    }

    /// Connects to PostgreSQL as the role of the tests, using tables that `administrator` owns
    /// and migrated before the server starts: as a server installed apart from the
    /// administrator of its database.
    pub(crate) fn connecting_as_a_role_that_does_not_own_the_tables(
        mut self,
        administrator: Administrator,
    ) -> Self {
        self.database_role = DatabaseRole::ApartFromTheAdministrator(administrator);
        self
    }

    /// Starts on an empty database, as a server does the first time: the organization
    /// and its first workspace are the server's to make, and [`ROOT_WORKSPACE_ID`] and
    /// [`TEST_WORKSPACE_ID`] name nothing.
    pub(crate) fn on_an_empty_database(mut self) -> Self {
        self.database = Database::Empty;
        self
    }

    /// Imports the built-in templates at startup, for tests that need them.
    pub(crate) fn with_templates(mut self) -> Self {
        self.with_templates = true;
        self
    }

    /// Serves everything under a path prefix such as `/boards`.
    pub(crate) fn base_path(mut self, base_path: &str) -> Self {
        base_path.clone_into(&mut self.base_path);
        self
    }

    /// Keeps the metrics and serves them at `address` (`metrics_address`).
    pub(crate) fn metrics_at(mut self, address: &str) -> Self {
        self.metrics_at = Some(address.to_owned());
        self
    }

    /// Trusts the certificate (DER) of a provider of the test's own.
    pub(crate) fn trusting_oidc_provider(mut self, certificate_der: &[u8]) -> Self {
        self.oidc_roots.push(certificate_der.to_vec());
        self
    }

    /// Changes the configuration before the server starts.
    pub(crate) fn configure(mut self, change: impl FnOnce(&mut Configuration) + 'static) -> Self {
        self.configure.push(Box::new(change));
        self
    }

    /// Delivers through the test's SMTP sink.
    pub(crate) fn smtp(mut self, settings: fvoci_server::config::smtp::SmtpSettings) -> Self {
        self.smtp = Some(settings);
        self
    }

    /// Sends mail by the way of `settings` (a fake provider's), with the limits of `smtp`.
    pub(crate) fn mail(
        mut self,
        (smtp, mail): (
            fvoci_server::config::smtp::SmtpSettings,
            fvoci_server::config::mail::MailSettings,
        ),
    ) -> Self {
        self.smtp = Some(smtp);
        self.mail = Some(mail);
        self
    }

    /// Gives the server these settings of the search: its limit and its time.
    pub(crate) fn search(mut self, settings: fvoci_server::config::search::SearchSettings) -> Self {
        self.search = Some(settings);
        self
    }

    /// Listens on `port` of 127.0.0.1 instead of any free one: for a tunnel that
    /// forwards to a port it was told.
    pub(crate) fn listen_on(mut self, port: u16) -> Self {
        self.listen_port = port;
        self
    }

    /// Gives the server these keys of the providers' events of mail.
    pub(crate) fn mail_events(
        mut self,
        settings: fvoci_server::config::mail_events::MailEventSettings,
    ) -> Self {
        self.mail_events = Some(settings);
        self
    }

    /// Gives the server these keys of the AI assistant.
    pub(crate) fn ai(mut self, settings: fvoci_server::config::ai::AiSettings) -> Self {
        self.ai = Some(settings);
        self
    }

    /// Gives the server these Google Maps geo proxy settings.
    pub(crate) fn geo(mut self, settings: fvoci_server::config::geo::GeoSettings) -> Self {
        self.geo = Some(settings);
        self
    }

    /// Points the server at an S3-compatible file store.
    pub(crate) fn s3(mut self, settings: fvoci_server::config::S3Config) -> Self {
        self.s3 = Some(settings);
        self
    }

    /// Opens the administration socket at `path` (`serve_admin_socket`).
    pub(crate) fn admin_socket(mut self, path: &Path) -> Self {
        self.admin_socket = Some(path.to_owned());
        self
    }

    /// Reads the certificate and the key for `serve_https` from these files. The server only
    /// serves TLS if the configuration turns `serve_https` on as well; the clients of
    /// [`TestServer`] do not speak it.
    pub(crate) fn tls_files(mut self, tls_files: TlsFiles) -> Self {
        self.tls_files = Some(tls_files);
        self
    }

    /// Starts the test server and waits until it is listening.
    pub(crate) async fn start(self) -> TestServer {
        Box::pin(self.try_start())
            .await
            .expect("the test server starts")
    }

    /// Builds the server [`Configuration`] from this setup.
    fn build_config(
        &mut self,
        directory: &Path,
        database: &TestDatabase,
        web_app_path: &Path,
    ) -> Configuration {
        let mut config = Configuration {
            database_connection: database.database_connection().to_owned(),
            web_app_path: web_app_path.display().to_string(),
            file_storage: if self.s3.is_some() { "s3" } else { "local" }.to_owned(),
            file_storage_path: directory.join("uploads").display().to_string(),
            allow_public_links: self.allow_public_links,
            // Pings are tested on their own; elsewhere they would only be noise.
            skip_websocket_pings: true,
            // Importing the templates is slow; only tests that ask for them pay it.
            skip_template_init: !self.with_templates,
            // Whom to tell, and the papers, are worked off where a test says so (`tend_*`):
            // a task that reads the database every second is in the way of counted reads.
            notifications_by_hand: true,
            // Every client of a test comes from one address, and many sign in at once.
            // The limit by address is tested where a test turns it on.
            login_address_attempts_per_minute: 0,
            // The webhooks are posted where a test says so (`tend_webhooks`), to sinks
            // on 127.0.0.1; the guard of the addresses is tested where a test turns
            // this off.
            webhooks: WebhookSettings {
                webhook_allow_private_addresses: true,
                webhooks_by_hand: true,
                ..WebhookSettings::default()
            },
            // The executable of the tests is no server: the workers of editing together
            // are started from the worker of the tests, which is built with what the
            // tests ask of a worker whatever the server's executable was last built
            // with.
            collab: CollabSettings {
                worker_command: Some(WorkerCommand::of_executable(
                    env!("CARGO_BIN_EXE_fvoci-test-worker").into(),
                )),
                ..CollabSettings::default()
            },
            ..Configuration::default()
        };
        if let Some(path) = &self.admin_socket {
            config.serve_admin_socket = true;
            config.admin_socket_path = path.display().to_string();
        }
        if let Some(address) = &self.metrics_at {
            address.clone_into(&mut config.metrics_address);
        }
        config
            .oidc_extra_root_certificates
            .clone_from(&self.oidc_roots);
        if let Some(smtp) = self.smtp.take() {
            config.smtp = smtp;
        }
        if let Some(mail) = self.mail.take() {
            config.mail = mail;
        }
        if let Some(search) = self.search.take() {
            config.search = search;
        }
        if let Some(mail_events) = self.mail_events.take() {
            config.mail_events = mail_events;
        }
        config.ai = self.ai.take().unwrap_or_default();
        config.geo = self.geo.take().unwrap_or_default();
        if let Some(s3) = self.s3.take() {
            config.file_storage_s3 = s3;
        }
        if config.mail_enabled() {
            config.secret_key.get_or_insert_with(|| {
                use base64::Engine as _;
                fvoci_server::auth::sealed::SecretKey::from_base64(
                    &base64::engine::general_purpose::STANDARD.encode([42_u8; 32]),
                )
                .expect("valid test secret key")
            });
        }
        for change in self.configure.drain(..) {
            change(&mut config);
        }
        config
    }

    /// Starts the server, or returns why it would not start.
    pub(crate) async fn try_start(mut self) -> anyhow::Result<TestServer> {
        let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("api-tests")
            .join(new_id());
        let web_app_path = directory.join("web");
        write_test_web_app(&web_app_path);

        let database = test_database(self.database_role).await;
        let config = self.build_config(&directory, &database, &web_app_path);

        let seeded = if self.database == Database::Seeded {
            Some(seed_workspaces(&config).await)
        } else {
            None
        };
        let mut server = match Box::pin(Server::new(config.clone(), &self.base_path)).await {
            Ok(server) => server,
            Err(error) => {
                // The database of a server that did not start is of no further use.
                database.remove().await;
                return Err(error);
            }
        };
        if let Some(tls_files) = self.tls_files {
            server = server.with_tls_files(tls_files);
        }
        let app = match seeded {
            Some(org_id) => server
                .app()
                .scoped(fvoci_store::Tenant::org(&org_id).expect("the fixture organization")),
            None => server.app().clone(),
        };
        app.sweep_by_hand();
        let metrics_address = server.metrics_address();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", self.listen_port))
            .await
            .expect("a local port is free");
        let address = listener.local_addr().expect("the listener has an address");
        let (shutdown, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve(listener, async move {
            let _ = stopped.await;
        }));

        let base_url = format!("http://{address}{}", self.base_path);
        let mut server = TestServer {
            app,
            metrics_address,
            client: Client::new(&base_url, ""),
            client2: Client::new(&base_url, ""),
            base_url,
            stranger: tokio::sync::OnceCell::new(),
            shutdown,
            serving,
            database,
            directory,
            config: Box::new(config),
            base_path: self.base_path.clone(),
        };
        if self.one_user {
            server.initialize_one_user().await;
        }
        Ok(server)
    }
}

fn write_test_web_app(web_app_path: &std::path::Path) {
    std::fs::create_dir_all(web_app_path.join("static")).expect("the web directory is created");
    std::fs::write(
        web_app_path.join("index.html"),
        "<html><head><base href=\"{{.BaseURL}}/\"></head><body>test web app</body></html>",
    )
    .expect("the index page is written");
    std::fs::write(
        web_app_path.join("static").join("main.js"),
        "console.log('test');",
    )
    .expect("a static file is written");
}

/// Stores the organization of a test server and its two workspaces, the root workspace first.
async fn seed_workspaces(config: &Configuration) -> String {
    let store = Store::connect(&config.database_connection)
        .await
        .expect("the test database takes the schema");
    let workspace = |workspace_id: &str| Workspace {
        id: workspace_id.to_owned(),
        ..Workspace::default()
    };
    let org_id = store
        .create_organization("", &workspace(ROOT_WORKSPACE_ID))
        .await
        .expect("the organization of the test server is stored");
    let ours = store.for_org(&org_id).expect("an identifier");
    for workspace_id in [TEST_WORKSPACE_ID, HIDDEN_WORKSPACE_ID] {
        ours.create_workspace(&workspace(workspace_id))
            .await
            .expect("a further workspace of the test server is stored");
    }
    store.close().await;
    org_id
}

impl TestServer {
    /// Initializes the one-user fixture and scopes test-only direct store operations.
    async fn initialize_one_user(&mut self) {
        self.client = self
            .register_and_login(USER1_USERNAME, "user1@sample.com", PASSWORD)
            .await;
        self.client2 = self.client.clone();
        let workspaces = self
            .app
            .store()
            .workspaces_of_user(
                &self.client.me().await.id,
                fvoci_store::Making::with_password(),
            )
            .await
            .expect("the founder's workspace");
        self.app = self.app.scoped(
            fvoci_store::Tenant::org(&workspaces[0].org_id).expect("the fixture organization"),
        );
    }

    /// `InitBasic`: registers and signs in `user1`, who starts the organization, on the first
    /// client and `user2`, whom a link for members lets in, on the second.
    pub(crate) async fn init_basic(mut self) -> Self {
        self.client = self
            .register_and_login(USER1_USERNAME, "user1@sample.com", PASSWORD)
            .await;
        self.client2 = self
            .register_and_login(USER2_USERNAME, "user2@sample.com", PASSWORD)
            .await;
        self
    }

    /// The identifier of a user who exists and never signs in: somebody to make boards
    /// and blocks on behalf of where the test's own users must not be involved. The
    /// user is stored on first use, past the registration route.
    pub(crate) async fn stranger(&self) -> String {
        self.stranger
            .get_or_init(|| async {
                let mut user = User {
                    id: new_id(),
                    username: "stranger".to_owned(),
                    email: "stranger@sample.com".to_owned(),
                    ..User::default()
                };
                self.app
                    .store()
                    .create_user(&mut user)
                    .await
                    .expect("the stranger is stored");
                user.id
            })
            .await
            .clone()
    }

    /// The stranger ([`Self::stranger`]) as a member of the workspace `workspace_id`:
    /// somebody to make boards on behalf of who may be their admin, as only who works
    /// in a board's workspace is.
    pub(crate) async fn stranger_in(&self, workspace_id: &str) -> String {
        let user_id = self.stranger().await;
        self.app
            .store()
            .add_workspace_member(workspace_id, &user_id, fvoci_model::WorkspaceRole::Member)
            .await
            .expect("the stranger works in the workspace");
        user_id
    }

    /// The store as the system organization reaches it: where the built-in templates
    /// are, which no other organization changes.
    pub(crate) fn system_store(&self) -> Store {
        self.app
            .store()
            .for_org(fvoci_store::SYSTEM_ORG_ID)
            .expect("the system organization's identifier")
    }

    /// A client without a session.
    pub(crate) fn anonymous(&self) -> Client {
        Client::new(&self.base_url, "")
    }

    /// A client that carries the given session token.
    pub(crate) fn client_with_token(&self, token: &str) -> Client {
        Client::new(&self.base_url, token)
    }

    /// `RegisterAndLogin`: makes an account and returns a client signed in as it. The
    /// first of a server registers and starts the organization ([`ORG_NAME`]); everybody after
    /// accepts a link for members into the root workspace
    /// ([`TestServer::member_link`]), as a server that holds one organization has it.
    pub(crate) async fn register_and_login(
        &self,
        username: &str,
        email: &str,
        password: &str,
    ) -> Client {
        let bootstrapped = self
            .app
            .store()
            .is_bootstrapped()
            .await
            .expect("the instance is read");
        if bootstrapped {
            let request = serde_json::json!({
                "token": self.member_link().await,
                "account": { "username": username, "email": email, "password": password },
            });
            self.anonymous()
                .post("/invitations/accept", &request)
                .await
                .check_ok();
        } else {
            let request = RegisterRequest {
                username: username.to_owned(),
                email: email.to_owned(),
                password: password.to_owned(),
                display_name: String::new(),
                organization_name: ORG_NAME.to_owned(),
                language: String::new(),
                ..RegisterRequest::default()
            };
            self.anonymous()
                .post("/register", &request)
                .await
                .check_created();
        }
        let client = self.login(email, password).await;
        self.let_into_the_second_workspace(&client.me().await.id)
            .await;
        client
    }

    /// The root workspace: the oldest workspace of the organization, made with it.
    pub(crate) async fn root_workspace(&self) -> fvoci_model::Workspace {
        self.app
            .store()
            .get_workspaces()
            .await
            .expect("the workspaces are read")
            .into_iter()
            .next()
            .expect("the organization has a workspace")
    }

    /// The token of a new link that makes members of the root workspace, made past the
    /// route on behalf of an administrator of that workspace: the oldest one it has.
    pub(crate) async fn member_link(&self) -> String {
        let workspace = self.root_workspace().await;
        let admins = self
            .app
            .store()
            .texts_unchecked(&format!(
                "SELECT CAST(user_id AS TEXT) FROM workspace_members WHERE role = 'admin' \
                 AND CAST(workspace_id AS TEXT) = '{}' ORDER BY created_at, user_id",
                workspace.id
            ))
            .await
            .expect("the administrators of the root workspace are read");
        let inviter = admins
            .first()
            .expect("the root workspace has an administrator to invite on behalf of");
        self.app
            .invite(&workspace.id, inviter, fvoci_server::app::Inviting::Members)
            .await
            .expect("a link for members is made")
            .token
            .expect("a new link comes with its token")
    }

    /// Lets a user into the second workspace of the test server, [`TEST_WORKSPACE_ID`], where
    /// most tests make their boards. Whoever registers is in the root workspace, the
    /// organization's default workspace; the users of a test work in both. A server
    /// started on an empty database has no second workspace to be let into.
    pub(crate) async fn let_into_the_second_workspace(&self, user_id: &str) {
        if self.app.store().tenant() == fvoci_store::Tenant::Unset {
            return;
        }
        match self
            .app
            .store()
            .add_workspace_member(
                TEST_WORKSPACE_ID,
                user_id,
                fvoci_model::WorkspaceRole::Member,
            )
            .await
        {
            Ok(()) => {}
            Err(error) if error.is_not_found() => {}
            Err(error) => panic!("the user is let into the second workspace: {error}"),
        }
    }

    /// The user of the client, made a member, and no administrator, of every workspace
    /// they are in: for a test about a member, of the first user, who administers the
    /// workspace they made.
    pub(crate) async fn me_as_no_admin(&self, client: &Client) -> User {
        let user = client.me().await;
        self.app
            .store()
            .execute_unchecked(&format!(
                "UPDATE workspace_members SET role = 'member' WHERE user_id = '{}' \
                 AND role = 'admin'",
                user.id
            ))
            .await
            .expect("the user administers no workspace");
        user
    }

    /// `Login`: returns a client signed in as an existing user, named by its email
    /// address or by its handle, whose address is looked up: a login is by the address.
    pub(crate) async fn login(&self, who: &str, password: &str) -> Client {
        let email = self.email_of(who).await;
        let mut client = self.anonymous();
        client.login(&email, password).await.check_no_content();
        client
    }

    /// The email address of the account `who` names: an address as it is, a handle by
    /// the account that has it.
    pub(crate) async fn email_of(&self, who: &str) -> String {
        if who.contains('@') {
            return who.to_owned();
        }
        self.app
            .store()
            .account_by_username(who)
            .await
            .unwrap_or_else(|error| panic!("an account has the handle {who:?}: {error}"))
            .email
    }

    /// Makes one more account, which a link for members lets in, and signs it in.
    pub(crate) async fn add_user(&self, username: &str) -> Client {
        self.register_and_login(username, &format!("{username}@sample.com"), PASSWORD)
            .await
    }

    /// Shares a board, past the route and on behalf of nobody, and returns the read
    /// token the server made for it.
    pub(crate) async fn share(&self, board_id: &str) -> String {
        self.app
            .set_public_link(board_id, PublicLinkChange::On, "")
            .await
            .expect("the board is shared")
            .token
    }

    /// `CreateBoard`: creates an empty board as the first client's user.
    pub(crate) async fn create_board(
        &self,
        workspace_id: &str,
        board_type: ContainerVisibility,
    ) -> Container {
        let board = Container {
            workspace_id: workspace_id.to_owned(),
            visibility: board_type,
            ..Container::default()
        };
        self.client
            .post(&format!("/w/{workspace_id}/boards"), &board)
            .await
            .created_json()
    }

    /// Stops the server, removes its database and files, and returns how serving ended.
    /// For servers that are expected to refuse to serve.
    pub(crate) async fn stop(self) -> anyhow::Result<()> {
        let _ = self.shutdown.send(());
        let served = self.serving.await.expect("the server task does not panic");
        self.database.remove().await;
        let _ = std::fs::remove_dir_all(&self.directory);
        served
    }

    /// Stops the server as a server that is killed stops, past what it does when it
    /// is asked to stop (`abandon`, which is given the application), and starts another
    /// on the same database and files, with the clients signed in as they were.
    pub(crate) async fn killed_and_started_again(self, abandon: impl AsyncFnOnce(&App)) -> Self {
        abandon(&self.app).await;
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops");
        let server = Server::new((*self.config).clone(), &self.base_path)
            .await
            .expect("the server starts again");
        let app = server.app().scoped(self.app.store().tenant());
        app.sweep_by_hand();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("a local port is free");
        let address = listener.local_addr().expect("the listener has an address");
        let (shutdown, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve(listener, async move {
            let _ = stopped.await;
        }));
        let base_url = format!("http://{address}{}", self.base_path);
        let again = |client: &Client| Client {
            base_url: base_url.clone(),
            ..client.clone()
        };
        Self {
            app,
            metrics_address: None,
            client: again(&self.client),
            client2: again(&self.client2),
            base_url: base_url.clone(),
            stranger: self.stranger,
            shutdown,
            serving,
            database: self.database,
            directory: self.directory,
            config: self.config,
            base_path: self.base_path,
        }
    }

    /// Stops the server cleanly, and keeps its database and files for another server
    /// to start on.
    pub(crate) async fn stop_keeping_data(self) -> KeptData {
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops cleanly");
        KeptData {
            database: self.database,
            directory: self.directory,
        }
    }

    /// Runs `statement` on the server's database as the owner of its tables, past the
    /// server: what the server's role may not, such as renaming or dropping a table, for
    /// the tests of a database that fails.
    pub(crate) async fn execute_as_administrator(&self, statement: &str) {
        let administrator = Store::open(self.database.administrator_database_connection())
            .await
            .expect("the owner of the tables connects");
        // The owner, a superuser, is held by no policy: the statement needs no tenant.
        let done = administrator.execute_unchecked(statement).await;
        administrator.close().await;
        done.unwrap_or_else(|error| panic!("{statement}: {error}"));
    }

    /// Stops the server and removes its temporary database and files.
    pub(crate) async fn teardown(self) {
        let _ = self.shutdown.send(());
        self.serving
            .await
            .expect("the server task does not panic")
            .expect("the server stops cleanly");
        self.database.remove().await;
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// The database and the files of a test server that stopped.
pub(crate) struct KeptData {
    database: TestDatabase,
    directory: PathBuf,
}

impl KeptData {
    /// Removes the database and the files.
    pub(crate) async fn remove(self) {
        self.database.remove().await;
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

/// An HTTP client for the API that carries one session token.
#[derive(Debug, Clone)]
pub(crate) struct Client {
    http: reqwest::Client,
    base_url: String,
    /// The session token; nothing is sent while it is empty.
    pub(crate) token: String,
    /// How the token is sent.
    carrier: Carrier,
}

/// How a client presents its session token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carrier {
    /// In the `Authorization` header, as a client that is no browser does.
    Bearer,
    /// In the session cookie, as a browser does.
    Cookie,
}

/// The name of the session cookie of a server reached over plain HTTP, as the test
/// servers are.
pub(crate) const SESSION_COOKIE: &str = "fvoci_session";

impl Client {
    pub(crate) fn new(base_url: &str, token: &str) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("an HTTP client can be built"),
            base_url: base_url.to_owned(),
            token: token.to_owned(),
            carrier: Carrier::Bearer,
        }
    }

    /// This client, answered with a redirect instead of following it: a test server's
    /// `server_url` is the default, which leads to whatever listens on port 8000 of the
    /// machine, if anything does.
    pub(crate) fn not_following_redirects(&self) -> Self {
        Self {
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(30))
                .build()
                .expect("an HTTP client can be built"),
            ..self.clone()
        }
    }

    /// This client's session as a browser has it: the token goes out in the session
    /// cookie instead of the `Authorization` header.
    pub(crate) fn as_browser(&self) -> Self {
        Self {
            carrier: Carrier::Cookie,
            ..self.clone()
        }
    }

    /// Adds the client's token to a request, the way this client presents it.
    fn authorized(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if self.token.is_empty() {
            return request;
        }
        match self.carrier {
            Carrier::Bearer => request.bearer_auth(&self.token),
            Carrier::Cookie => request.header("Cookie", format!("{SESSION_COOKIE}={}", self.token)),
        }
    }

    /// The address of a path as it is written, with nothing put before it but the
    /// server's own address: for the paths outside the API, and for those that are
    /// written out in full.
    pub(crate) fn root_url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// The websocket address of the server.
    pub(crate) fn websocket_url(&self) -> String {
        format!("{}/ws", self.base_url.replacen("http", "ws", 1))
    }

    /// A request to an API path such as `/boards`, with the headers every API request
    /// needs. For requests the shorthand methods do not cover.
    pub(crate) fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let mut request = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base_url))
            .header("X-Requested-With", "XMLHttpRequest");
        request = self.authorized(request);
        request
    }

    /// A request to an API path with the client's token and nothing else: without the
    /// header of the request-forgery check, as a link or an image tag asks.
    pub(crate) fn bare_request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.authorized(
            self.http
                .request(method, format!("{}/api/v1{path}", self.base_url)),
        )
    }

    /// A request to any path of the server, with no headers added.
    pub(crate) fn raw_request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http.request(method, self.root_url(path))
    }
}

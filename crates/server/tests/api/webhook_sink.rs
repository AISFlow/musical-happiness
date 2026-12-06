//! A receiver of the organizations' webhooks on a loopback port, and what the tests do
//! with one: register an endpoint through the API, post what it is owed, and read what
//! it heard.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use fvoci_model::WebhookEvent;
use fvoci_server::config::Configuration;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use crate::common::{Client, TestServer};

/// Every event an endpoint may hear of.
pub(crate) const EVERY_EVENT: [&str; 7] = [
    "card.created",
    "card.updated",
    "card.deleted",
    "comment.added",
    "form.submitted",
    "member.joined",
    "member.left",
];

/// One post a sink heard.
#[derive(Debug, Clone)]
pub(crate) struct Heard {
    /// Its headers.
    pub(crate) headers: HeaderMap,
    /// Its body, as it was sent.
    pub(crate) raw: Vec<u8>,
}

impl Heard {
    /// Its body, read as the event it is: a post that is no event fails the test.
    pub(crate) fn event(&self) -> WebhookEvent {
        serde_json::from_slice(&self.raw).expect("a post is an event")
    }

    /// Its body, read: an event, as [`Self::event`] checks.
    pub(crate) fn body(&self) -> Value {
        self.event();
        serde_json::from_slice(&self.raw).expect("a post is JSON")
    }

    /// Its body's `type`.
    pub(crate) fn kind(&self) -> String {
        let body = self.body();
        body["type"]
            .as_str()
            .expect("an event has a type")
            .to_owned()
    }
}

/// A receiver that answers every post with one status, and keeps what it heard.
#[derive(Debug, Clone)]
pub(crate) struct WebhookSink {
    /// Where it listens.
    pub(crate) url: String,
    heard: Arc<Mutex<Vec<Heard>>>,
    status: Arc<Mutex<StatusCode>>,
    held: Option<Arc<Semaphore>>,
}

impl WebhookSink {
    /// A sink that answers 204 at once.
    pub(crate) async fn start() -> Self {
        Self::serve(None).await
    }

    /// A sink that answers each post, 204, only once [`Self::release`] lets it: what
    /// it holds are posts under way.
    pub(crate) async fn holding() -> Self {
        Self::serve(Some(Arc::new(Semaphore::new(0)))).await
    }

    async fn serve(held: Option<Arc<Semaphore>>) -> Self {
        let heard: Arc<Mutex<Vec<Heard>>> = Arc::default();
        let status = Arc::new(Mutex::new(StatusCode::NO_CONTENT));
        let router = Router::new().route(
            "/hook",
            post({
                let heard = Arc::clone(&heard);
                let status = Arc::clone(&status);
                let held = held.clone();
                move |headers: HeaderMap, body: axum::body::Bytes| async move {
                    heard.lock().expect("the sink").push(Heard {
                        headers,
                        raw: body.to_vec(),
                    });
                    if let Some(held) = held {
                        held.acquire().await.expect("the sink is open").forget();
                    }
                    *status.lock().expect("the status")
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port for the sink");
        let address = listener.local_addr().expect("an address");
        tokio::spawn(async move { axum::serve(listener, router).await });
        Self {
            url: format!("http://{address}/hook"),
            heard,
            status,
            held,
        }
    }

    /// Lets a sink that holds its posts answer `posts` more of them.
    pub(crate) fn release(&self, posts: usize) {
        self.held
            .as_ref()
            .expect("a sink that holds")
            .add_permits(posts);
    }

    /// Waits until it heard `count` posts at least.
    pub(crate) async fn hears(&self, count: usize) {
        let heard = async {
            while self.heard().len() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(30), heard)
            .await
            .unwrap_or_else(|_| panic!("{count} posts heard, not {}", self.heard().len()));
    }

    /// Answers every post from now on with `status`.
    pub(crate) fn answer(&self, status: StatusCode) {
        *self.status.lock().expect("the status") = status;
    }

    /// What it heard so far.
    pub(crate) fn heard(&self) -> Vec<Heard> {
        self.heard.lock().expect("the sink").clone()
    }

    /// The types of what it heard so far, in order.
    pub(crate) fn kinds(&self) -> Vec<String> {
        self.heard().iter().map(Heard::kind).collect()
    }

    /// Forgets what it heard.
    pub(crate) fn clear(&self) {
        self.heard.lock().expect("the sink").clear();
    }
}

/// What a server that registers webhooks needs: a key to seal their secrets with, and
/// leave to post to the loopback sinks. (The harness posts only when told to.)
pub(crate) fn with_webhooks(config: &mut Configuration) {
    config.secret_key = Some(crate::oidc::secret_key());
    config.webhooks.webhook_allow_private_addresses = true;
}

/// Registers an endpoint of the organization `org_id` posting `events` to `url`, as its
/// administrator `client`, for the workspace `workspace_id` or the whole organization;
/// answers its identifier and its secret.
pub(crate) async fn register(
    client: &Client,
    org_id: &str,
    url: &str,
    events: &[&str],
    workspace_id: Option<&str>,
) -> (String, String) {
    let mut new = json!({"url": url, "events": events});
    if let Some(workspace_id) = workspace_id {
        new["workspaceId"] = json!(workspace_id);
    }
    let made: Value = client
        .post(&format!("/org/{org_id}/webhooks"), &new)
        .await
        .created_json();
    (
        made["endpoint"]["id"]
            .as_str()
            .expect("an identifier")
            .to_owned(),
        made["secret"].as_str().expect("a secret").to_owned(),
    )
}

/// Posts what the webhooks are owed, now, once the writes in the background are done:
/// a job that could not do its work fails the test, which an empty receiver would not
/// tell from nothing owed. A post a receiver refused is work done: it is settled.
pub(crate) async fn deliver(server: &TestServer) {
    let finished = server
        .app
        .finish_background(std::time::Duration::from_secs(5))
        .await;
    assert!(finished, "the writes in the background are done");
    assert!(
        fvoci_server::app::tend_webhooks(&server.app).await,
        "the webhook job did all its work"
    );
}

/// Registers an endpoint of the first organization of `server`, posting every event
/// to `url`, as its first client, who administers it.
pub(crate) async fn hear_everything(server: &TestServer, url: &str) {
    let org_id = crate::oidc::org_of(server).await;
    register(&server.client, &org_id, url, &EVERY_EVENT, None).await;
}

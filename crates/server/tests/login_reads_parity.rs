//! A login that is refused reads the database alike whether its address is an account's:
//! the reads are counted by an observer of the store around each request, with no scrape
//! of the metrics and no work in the background among them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use fvoci_model::new_id;
use fvoci_server::Server;
use fvoci_server::config::Configuration;
use fvoci_store::testing::TestDatabase;
use fvoci_store::{Access, Call, Observer};
use reqwest::StatusCode;
use serde_json::{Value, json};

/// The reads of the store that a request asked for.
#[derive(Debug, Clone, Default)]
struct Reads(Arc<AtomicU64>);

impl Observer for Reads {
    fn called(&self, call: Call) {
        if call.access == Access::Read && fvoci_server::scheduler::in_http_request() {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn waited_for_connection(&self, _waited: Duration) {}
}

#[tokio::test]
async fn a_refused_login_reads_alike_whether_its_address_is_an_account() {
    let directory = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("login-reads-parity")
        .join(new_id());
    let database = TestDatabase::create().await;
    let config = Configuration {
        database_connection: database.database_connection().to_owned(),
        file_storage: "local".to_owned(),
        file_storage_path: directory.join("uploads").display().to_string(),
        skip_template_init: true,
        notifications_by_hand: true,
        // Both logins come from one address: only the limit by the address given counts.
        login_address_attempts_per_minute: 0,
        ..Configuration::default()
    };
    let server = Server::new(config, "").await.expect("the server starts");
    let reads = Reads::default();
    let observed = server.app().store().observe(Box::new(reads.clone()));
    assert!(observed, "a server without metrics observes nothing itself");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await;
    let listener = listener.expect("a local port is free");
    let address = listener.local_addr().expect("its address");
    let api = format!("http://{address}/api/v1");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve(listener, async move {
        let _ = stopped.await;
    }));
    let http = reqwest::Client::new();
    let post = async |path: &str, body: Value| {
        let request = http.post(format!("{api}{path}")).json(&body);
        let request = request.header("X-Requested-With", "XMLHttpRequest");
        request.send().await.expect("the server answers").status()
    };
    let account = json!({
        "username": "user1", "email": "user1@sample.com", "password": "Pa$$word1",
        "organizationName": "The Firm",
    });
    assert_eq!(post("/register", account).await, StatusCode::CREATED);

    // The reads of one login with the same wrong password, which is refused.
    let refused = async |email: &str| {
        let before = reads.0.load(Ordering::SeqCst);
        let login = json!({"email": email, "password": "not the password"});
        let answer = post("/login", login).await;
        assert_eq!(answer, StatusCode::UNAUTHORIZED, "{email}");
        reads.0.load(Ordering::SeqCst) - before
    };
    // Four of each: an address has five failures before it has to wait.
    for attempt in 1..=4 {
        let existing = refused("user1@sample.com").await;
        let missing = refused("nobody@example.com").await;
        assert!(existing > 0, "attempt {attempt}: a login reads");
        assert_eq!(existing, missing, "attempt {attempt}: an account, and none");
    }

    let _ = stop.send(());
    let ended = serving.await.expect("the server's task ends");
    ended.expect("the server stops");
    database.remove().await;
    let _ = std::fs::remove_dir_all(&directory);
}

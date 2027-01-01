//! A login that is refused calls the store alike whether its email address is an
//! account's: the calls of the store are counted by an observer around each request, as
//! the pair `(reads, writes)`, with no scrape of the metrics and no work in the
//! background among them. What is counted is calls, not statements: a call is one
//! transaction, or one connection for a read.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use fvoci_model::new_id;
use fvoci_server::Server;
use fvoci_server::config::Configuration;
use fvoci_store::testing::TestDatabase;
use fvoci_store::{Access, Call, Observer};
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::net::TcpListener;

/// The calls of the store that requests asked for: those that read, and those that wrote.
#[derive(Debug, Clone, Default)]
struct Calls {
    reads: Arc<AtomicU64>,
    writes: Arc<AtomicU64>,
}

impl Calls {
    /// `(reads, writes)` so far.
    fn so_far(&self) -> (u64, u64) {
        let (reads, writes) = (&self.reads, &self.writes);
        (reads.load(Ordering::SeqCst), writes.load(Ordering::SeqCst))
    }
}

impl Observer for Calls {
    fn called(&self, call: Call) {
        if fvoci_server::scheduler::in_http_request() {
            let count = match call.access {
                Access::Read => &self.reads,
                Access::Write => &self.writes,
            };
            count.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn waited_for_connection(&self, _waited: Duration) {}
}

/// The configuration of a server on `database` that keeps its files under `directory`.
fn configuration(database: &TestDatabase, directory: &Path) -> Configuration {
    Configuration {
        database_connection: database.database_connection().to_owned(),
        file_storage: "local".to_owned(),
        file_storage_path: directory.join("uploads").display().to_string(),
        skip_template_init: true,
        notifications_by_hand: true,
        // Both logins come from one IP address: only the limit by the email address counts.
        login_address_attempts_per_minute: 0,
        ..Configuration::default()
    }
}

/// The status a POST of `body` to `url` is answered with.
async fn post(http: &Client, url: &str, body: Value) -> Result<StatusCode, String> {
    let request = http.post(url).json(&body);
    let request = request.header("X-Requested-With", "XMLHttpRequest");
    let answer = request.send().await;
    // In full, with its source: whether it timed out, was refused or was reset.
    let answer = answer.map_err(|error| format!("a request is not answered: {error:?}"))?;
    Ok(answer.status())
}

/// The calls `(reads, writes)` of one login of `email` with the same wrong password,
/// which is refused.
async fn refused_login(
    http: &Client,
    api: &str,
    calls: &Calls,
    email: &str,
) -> Result<(u64, u64), String> {
    let before = calls.so_far();
    let login = json!({"email": email, "password": "not the password"});
    let answer = post(http, &format!("{api}/login"), login).await?;
    if answer != StatusCode::UNAUTHORIZED {
        return Err(format!("the login of {email} is answered {answer}"));
    }
    let after = calls.so_far();
    Ok((after.0 - before.0, after.1 - before.1))
}

/// Removes `directory` with what is in it: one that is not there is clean already.
fn remove_directory(directory: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(directory) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} is not removed: {error}", directory.display())),
    }
}

/// What is wrong with the refused logins of `server`, which serves `api` on `listener`,
/// and with how it stops. Nothing fails here: what the test made is removed first.
async fn faults(server: Server, listener: TcpListener, api: &str) -> Vec<String> {
    let app = server.app().clone();
    let calls = Calls::default();
    let observed = app.store().observe(Box::new(calls.clone()));
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve(listener, async move {
        let _ = stopped.await;
    }));

    // What is checked here fails nothing yet: the server is stopped first, whatever
    // was found.
    let checked: Result<(), String> = async {
        if !observed {
            return Err("the store has an observer already".to_owned());
        }
        // What the server began at its start (its dictionary, what a former run left) is
        // over first: the five seconds below are for what the registration left alone.
        if !app.finish_background(Duration::from_secs(30)).await {
            return Err("what the server began at its start does not end".to_owned());
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| format!("no HTTP client: {error}"))?;
        let account = json!({
            "username": "user1", "email": "user1@sample.com", "password": "Pa$$word1",
            "organizationName": "The Firm",
        });
        let registered = post(&http, &format!("{api}/register"), account).await?;
        if registered != StatusCode::CREATED {
            return Err(format!("the registration is answered {registered}"));
        }
        // A registration writes: the writes of a request are counted, so that two
        // logins that count none alike wrote none.
        if calls.so_far().1 == 0 {
            return Err("the writes of the registration are not counted".to_owned());
        }
        // The registration stops waiting for its welcome board, which is made in a task
        // of the request's scope: it is over before a login is counted.
        if !app.finish_background(Duration::from_secs(5)).await {
            return Err("what the registration left to do does not end".to_owned());
        }
        // Four of each: an email address has five failures from one place before it waits.
        for attempt in 1..=4 {
            let existing = refused_login(&http, api, &calls, "user1@sample.com").await?;
            let missing = refused_login(&http, api, &calls, "nobody@example.com").await?;
            if existing.0 == 0 {
                return Err(format!("attempt {attempt}: a login reads nothing"));
            }
            if existing != missing {
                return Err(format!(
                    "attempt {attempt}: (reads, writes) are {existing:?} of an account, \
                     {missing:?} of none"
                ));
            }
        }
        Ok(())
    }
    .await;

    let mut failures: Vec<String> = checked.err().into_iter().collect();
    // A server that ended by itself hears nothing: how it ended says why.
    let _ = stop.send(());
    match serving.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => failures.push(format!("the server does not stop: {error:#}")),
        Err(error) => failures.push(format!("the server's task does not end: {error}")),
    }
    failures
}

#[tokio::test]
async fn a_refused_login_calls_the_store_alike_whether_its_email_address_is_an_accounts() {
    // Before anything is made: a port that is not to be had leaves nothing behind.
    let listener = TcpListener::bind(("127.0.0.1", 0)).await;
    let listener = listener.expect("a local port is free");
    let address = listener.local_addr().expect("its address");
    let directory = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("login-reads-parity")
        .join(new_id());
    let database = TestDatabase::create().await;
    // What goes wrong from here on is told after the database and the directory are
    // removed: a server that does not start, as what is found of one that does.
    let mut failures = match Server::new(configuration(&database, &directory), "").await {
        Ok(server) => faults(server, listener, &format!("http://{address}/api/v1")).await,
        Err(error) => vec![format!("the server does not start: {error:#}")],
    };
    failures.extend(remove_directory(&directory).err());
    // In a task of its own: `remove` panics if it cannot, and what was found is told
    // with that.
    if let Err(error) = tokio::spawn(database.remove()).await {
        failures.push(format!("the database is not removed: {error}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

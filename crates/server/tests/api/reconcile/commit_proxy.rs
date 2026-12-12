//! A proxy of PostgreSQL's wire protocol between the server and its database that loses
//! a `COMMIT`: the answer of one that PostgreSQL made, or the `COMMIT` itself, so that
//! the server cannot tell which and sees `StoreError::CommitOutcomeUnknown` either way.
//!
//! The `COMMIT` it loses is the first of a transaction that ran a statement holding the
//! armed text, so that the housekeeping's transactions in between are not taken for it.
//! A prepared statement is run by its name after its first parse, so the proxy keeps
//! which names hold the text on each connection.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use reqwest::Url;
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// What becomes of the `COMMIT` the proxy is armed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// PostgreSQL commits, and its answer is lost: the rows are there.
    Answer,
    /// The connection is lost before the `COMMIT` reaches PostgreSQL, which rolls the
    /// transaction back: the rows are not there.
    Commit,
}

type Armed = Arc<Mutex<Option<(Lost, &'static str)>>>;

/// The proxy, listening on a port of its own until it is dropped.
pub(crate) struct CommitProxy {
    port: u16,
    armed: Armed,
    serving: JoinHandle<()>,
}

impl CommitProxy {
    /// Listens for connections and relays each to `upstream` (`host:port`).
    pub(crate) async fn start(upstream: String) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("a local port is free");
        let port = listener.local_addr().expect("an address").port();
        let armed = Armed::default();
        let relayed = Arc::clone(&armed);
        let serving = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect(&upstream)
                    .await
                    .expect("PostgreSQL answers");
                tokio::spawn(relay(client, server, Arc::clone(&relayed)));
            }
        });
        Self {
            port,
            armed,
            serving,
        }
    }

    /// The port the proxy listens on.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// `url`, a PostgreSQL URL, through the proxy listening on `port`, in plain text:
    /// the proxy reads the messages, so the connection asks for no TLS. The URL is the
    /// caller's own, its address, port and TLS parameters dropped ([`WHERE_AND_HOW`]): its
    /// other parameters stay as they were, for the server's own parser to read.
    ///
    /// # Panics
    ///
    /// Where sqlx reaches `url` over TLS alone ([`demanded_tls`]): it is not reached in
    /// plain text. The lost-commit tests need a database that takes a connection without
    /// TLS, as the one `cargo xtask test` starts does.
    pub(crate) fn through(port: u16, url: &str) -> String {
        let options: PgConnectOptions = url.parse().expect("a PostgreSQL URL");
        if let Some(mode) = demanded_tls(&options) {
            panic!(
                "the test database demands TLS (sslmode={mode}): the commit proxy reads the \
                 protocol, so these tests need one reached without it"
            );
        }
        let mut through = Url::parse(url).expect("a PostgreSQL URL");
        through.set_host(Some("127.0.0.1")).expect("an address");
        through.set_port(Some(port)).expect("a port");
        let kept: Vec<(String, String)> = through
            .query_pairs()
            .filter(|(name, _)| !WHERE_AND_HOW.contains(&name.as_ref()))
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        through
            .query_pairs_mut()
            .clear()
            .extend_pairs(kept)
            .append_pair("sslmode", "disable");
        through.into()
    }

    /// Loses the next `COMMIT` of a transaction that ran a statement holding `text`.
    pub(crate) fn lose(&self, lost: Lost, text: &'static str) {
        *self.armed.lock().expect("not poisoned") = Some((lost, text));
    }

    /// Whether the `COMMIT` the proxy was armed for came.
    pub(crate) fn lost(&self) -> bool {
        self.armed.lock().expect("not poisoned").is_none()
    }
}

impl Drop for CommitProxy {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// The parameters of a URL that say where its database is, or how TLS reaches it: the
/// URL through the proxy has none of them but its own, so that the server reaches the
/// proxy, in plain text.
const WHERE_AND_HOW: [&str; 8] = [
    "host",
    "hostaddr",
    "port",
    "sslmode",
    "ssl-mode",
    "sslrootcert",
    "sslcert",
    "sslkey",
];

/// The TLS mode sqlx reaches the database of `options` in, as a URL spells it, where it
/// allows no plain text: the URL's `sslmode` (or `ssl-mode`, in any case, its value
/// decoded), else the environment's `PGSSLMODE`, as sqlx reads them.
fn demanded_tls(options: &PgConnectOptions) -> Option<&'static str> {
    match options.get_ssl_mode() {
        PgSslMode::Require => Some("require"),
        PgSslMode::VerifyCa => Some("verify-ca"),
        PgSslMode::VerifyFull => Some("verify-full"),
        PgSslMode::Disable | PgSslMode::Allow | PgSslMode::Prefer => None,
    }
}

/// `host:port` of a PostgreSQL URL: the port PostgreSQL listens on (5432) where it
/// names none.
pub(crate) fn host_of(url: &str) -> String {
    let options: PgConnectOptions = url.parse().expect("a PostgreSQL URL");
    format!("{}:{}", options.get_host(), options.get_port())
}

/// Relays one connection, the startup as it is and then message by message.
async fn relay(mut client: TcpStream, mut server: TcpStream, armed: Armed) {
    if relay_startup(&mut client, &mut server).await.is_err() {
        return;
    }
    let (client_read, client_write) = client.into_split();
    let (server_read, server_write) = server.into_split();
    let swallowing = AtomicBool::new(false);
    tokio::select! {
        () = to_server(client_read, server_write, &armed, &swallowing) => {}
        () = to_client(server_read, client_write, &swallowing) => {}
    }
}

/// The startup's messages have no type byte: refuses TLS itself (`N`), since it reads
/// the messages after, and relays the client's startup.
async fn relay_startup(client: &mut TcpStream, server: &mut TcpStream) -> std::io::Result<()> {
    const SSL_REQUEST: u32 = 80_877_103;
    loop {
        let mut head = [0_u8; 8];
        client.read_exact(&mut head).await?;
        let length = usize::try_from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]))
            .expect("a length fits");
        let code = u32::from_be_bytes([head[4], head[5], head[6], head[7]]);
        let mut rest = vec![0_u8; length.saturating_sub(8)];
        client.read_exact(&mut rest).await?;
        if code == SSL_REQUEST {
            client.write_all(b"N").await?;
            continue;
        }
        server.write_all(&head).await?;
        server.write_all(&rest).await?;
        return Ok(());
    }
}

/// One message: its type and the whole of it, type and length included.
async fn message(from: &mut OwnedReadHalf) -> std::io::Result<(u8, Vec<u8>)> {
    let mut head = [0_u8; 5];
    from.read_exact(&mut head).await?;
    let length = usize::try_from(u32::from_be_bytes([head[1], head[2], head[3], head[4]]))
        .expect("a length fits");
    let mut whole = head.to_vec();
    whole.resize(1 + length, 0);
    from.read_exact(&mut whole[5..]).await?;
    Ok((head[0], whole))
}

/// The strings at the start of a message's body, each ended by a zero byte.
fn strings(body: &[u8], count: usize) -> Vec<&[u8]> {
    body.split(|&byte| byte == 0).take(count).collect()
}

fn holds(sql: &[u8], text: &str) -> bool {
    sql.windows(text.len())
        .any(|window| window == text.as_bytes())
}

/// The statement a message runs: the text of a simple query or of a parse (whose
/// name is kept), or the kept text of the statement a bind names.
fn statement<'m>(
    kind: u8,
    body: &'m [u8],
    named: &'m mut HashMap<Vec<u8>, Vec<u8>>,
) -> Option<&'m [u8]> {
    match kind {
        b'Q' => Some(body.strip_suffix(b"\0").unwrap_or(body)),
        b'P' => {
            let parts = strings(body, 2);
            named.insert(parts[0].to_vec(), parts[1].to_vec());
            Some(parts[1])
        }
        b'B' => named.get(strings(body, 2)[1]).map(Vec::as_slice),
        _ => None,
    }
}

/// Relays the client's messages, and loses the `COMMIT` armed for.
async fn to_server(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    armed: &Armed,
    swallowing: &AtomicBool,
) {
    let mut named = HashMap::new();
    let mut ran_armed = false;
    while let Ok((kind, whole)) = message(&mut from).await {
        if let Some(sql) = statement(kind, &whole[5..], &mut named) {
            let sql = sql.trim_ascii();
            if sql.eq_ignore_ascii_case(b"COMMIT") || sql.eq_ignore_ascii_case(b"ROLLBACK") {
                let claimed = (ran_armed && sql.eq_ignore_ascii_case(b"COMMIT"))
                    .then(|| armed.lock().expect("not poisoned").take())
                    .flatten();
                ran_armed = false;
                match claimed {
                    Some((Lost::Commit, _)) => return,
                    Some((Lost::Answer, _)) => swallowing.store(true, Ordering::SeqCst),
                    None => {}
                }
            } else if let Some((_, text)) = *armed.lock().expect("not poisoned") {
                ran_armed |= holds(sql, text);
            }
        }
        if to.write_all(&whole).await.is_err() {
            return;
        }
    }
}

/// Relays the server's messages; once the answer of a `COMMIT` is to be lost, drops
/// what comes up to PostgreSQL's `ReadyForQuery`, and then the connection.
async fn to_client(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, swallowing: &AtomicBool) {
    while let Ok((kind, whole)) = message(&mut from).await {
        if swallowing.load(Ordering::SeqCst) {
            if kind == b'Z' {
                return;
            }
            continue;
        }
        if to.write_all(&whole).await.is_err() {
            return;
        }
    }
}

#[test]
fn an_address_without_a_port_is_postgresqls_and_the_proxy_asks_for_no_tls() {
    assert_eq!(
        host_of("postgres://u:p@127.0.0.1/db?sslmode=disable"),
        "127.0.0.1:5432"
    );
    assert_eq!(
        host_of("postgres://u:p@127.0.0.1:17070/db"),
        "127.0.0.1:17070"
    );
    assert_eq!(
        CommitProxy::through(
            9,
            "postgres://u:p@db.example/fvoci?sslmode=prefer&application_name=t"
        ),
        "postgres://u:p@127.0.0.1:9/fvoci?application_name=t&sslmode=disable"
    );
}

#[test]
#[should_panic(expected = "demands TLS (sslmode=verify-full)")]
fn a_database_that_demands_tls_is_not_reached_through_the_proxy_in_plain_text() {
    let _ = CommitProxy::through(9, "postgres://u:p@db.example/fvoci?sslmode=verify-full");
}

#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;
    use std::process::Command;

    use super::*;

    /// A port the proxy might listen on.
    const AT: u16 = 6543;

    /// Whether the proxy refuses to reach `url` in plain text.
    fn refused(url: &str) -> bool {
        catch_unwind(|| CommitProxy::through(AT, url)).is_err()
    }

    #[test]
    fn a_url_that_demands_tls_in_any_way_sqlx_reads_is_refused() {
        let let_through: Vec<&str> = [
            "postgres://fvoci@localhost:5432/fvoci?sslmode=require",
            "postgres://fvoci@localhost:5432/fvoci?sslmode=verify%2Dfull",
            "postgres://fvoci@localhost:5432/fvoci?ssl-mode=verify-ca",
            "postgres://fvoci@localhost:5432/fvoci?sslmode=REQUIRE",
            "postgres://fvoci@localhost:5432/fvoci?sslmode=disable&ssl-mode=Verify-Full",
        ]
        .into_iter()
        .filter(|url| !refused(url))
        .collect();
        assert_eq!(let_through, Vec::<&str>::new(), "each demands TLS");
    }

    #[test]
    fn the_url_through_the_proxy_reaches_the_proxy_in_plain_text() {
        let url = "postgres://fvoci@localhost:5432/fvoci?sslmode=prefer&host=/run/postgresql\
                   &hostaddr=192.0.2.1&port=5433&application_name=lost";
        let through = CommitProxy::through(AT, url);
        let options: PgConnectOptions = through.parse().expect("a URL sqlx reads");
        assert_eq!(
            (options.get_host(), options.get_port(), options.get_socket()),
            ("127.0.0.1", AT, None),
            "{through}"
        );
        assert!(
            matches!(options.get_ssl_mode(), PgSslMode::Disable),
            "{through}"
        );
        assert_eq!(
            (options.get_username(), options.get_database()),
            ("fvoci", Some("fvoci"))
        );
        let query: Vec<(String, String)> = Url::parse(&through)
            .expect("a URL")
            .query_pairs()
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(
            query,
            [pair("application_name", "lost"), pair("sslmode", "disable")],
            "the caller's other parameters, and no TLS: nothing more"
        );
    }

    /// The environment's `PGSSLMODE`, which sqlx takes where the URL names no mode, read
    /// in a run of this test binary of its own: set here, it would reach the connection
    /// of every test running beside it.
    #[test]
    fn a_tls_mode_the_environment_demands_is_refused_where_the_url_names_none() {
        let name = format!(
            "{}::refused_under_pgsslmode",
            module_path!().split_once("::").map_or("", |(_, path)| path)
        );
        let run = Command::new(std::env::current_exe().expect("this test binary"))
            .args(["--exact", &name, "--ignored", "--test-threads=1"])
            .env("PGSSLMODE", "verify-full")
            .output()
            .expect("this test binary runs");
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            run.status.success() && out.contains("1 passed"),
            "{out}\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    #[test]
    #[ignore = "run by a_tls_mode_the_environment_demands_is_refused_where_the_url_names_none"]
    fn refused_under_pgsslmode() {
        assert_eq!(
            std::env::var("PGSSLMODE").as_deref(),
            Ok("verify-full"),
            "run under PGSSLMODE=verify-full"
        );
        assert!(refused("postgres://fvoci@localhost:5432/fvoci"));
        assert!(
            !refused("postgres://fvoci@localhost:5432/fvoci?sslmode=disable"),
            "the URL's own mode is taken over the environment's"
        );
    }
}

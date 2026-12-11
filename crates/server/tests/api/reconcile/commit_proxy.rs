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

    /// `url`, a PostgreSQL URL, through the proxy listening on `port`.
    pub(crate) fn through(port: u16, url: &str) -> String {
        let (scheme, rest) = url.split_once("://").expect("a URL");
        let (user, rest) = rest.split_once('@').expect("a user");
        let (_, path) = rest.split_once('/').expect("a database");
        format!("{scheme}://{user}@127.0.0.1:{port}/{path}")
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

/// `host:port` of a PostgreSQL URL.
pub(crate) fn host_of(url: &str) -> String {
    let (_, rest) = url.split_once('@').expect("a user");
    rest.split_once('/').expect("a database").0.to_owned()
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

/// The startup's messages have no type byte: relays them, and the one-byte refusal of
/// TLS, until the client's startup itself.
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
        server.write_all(&head).await?;
        server.write_all(&rest).await?;
        if code != SSL_REQUEST {
            return Ok(());
        }
        let mut refusal = [0_u8; 1];
        server.read_exact(&mut refusal).await?;
        client.write_all(&refusal).await?;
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

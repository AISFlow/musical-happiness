//! Serving over TLS: `serve_https`.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, bail};
use axum::serve::Listener;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject as _;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};
use tokio_rustls::server::TlsStream;

use crate::config::ClientLog;

/// The TLS settings of a listener, and how its lines show a client
/// (`log_client_address`).
pub(crate) struct ServerConfig {
    rustls: Arc<rustls::ServerConfig>,
    client_log: ClientLog,
}

/// How long a client may take to complete the TLS handshake before the connection is
/// dropped, so that silent connections do not pile up.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long accepting pauses after an error that is not about one connection, such as
/// running out of file descriptors. The same pause the plain listener makes.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_secs(1);

/// The files that hold the server's certificate and private key, both in PEM format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsFiles {
    /// The certificate, followed by the certificates of its chain if any.
    pub certificate: PathBuf,
    /// The private key of the certificate.
    pub key: PathBuf,
}

impl Default for TlsFiles {
    /// Default certificate and key paths relative to the server's working directory.
    fn default() -> Self {
        Self {
            certificate: PathBuf::from("./cert/cert.pem"),
            key: PathBuf::from("./cert/key.pem"),
        }
    }
}

impl TlsFiles {
    /// The files that are not there, for the refusal to start without them.
    pub(crate) fn missing(&self) -> Vec<&std::path::Path> {
        [&self.certificate, &self.key]
            .into_iter()
            .filter(|path| !path.is_file())
            .map(PathBuf::as_path)
            .collect()
    }

    /// Reads the files into the settings of a TLS listener: TLS 1.2 and 1.3, no
    /// client certificates, HTTP/1.1; its lines show a client as `client_log` says.
    pub(crate) fn load(&self, client_log: &ClientLog) -> anyhow::Result<ServerConfig> {
        let certificates: Vec<CertificateDer<'static>> =
            CertificateDer::pem_file_iter(&self.certificate)
                .and_then(Iterator::collect)
                .with_context(|| {
                    format!(
                        "reading the certificate file {}",
                        self.certificate.display()
                    )
                })?;
        if certificates.is_empty() {
            bail!(
                "the certificate file {} holds no certificate",
                self.certificate.display()
            );
        }
        let key = PrivateKeyDer::from_pem_file(&self.key)
            .with_context(|| format!("reading the key file {}", self.key.display()))?;

        // The provider is named because the dependency tree holds two, and rustls
        // refuses to pick one by itself then.
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .context("choosing the TLS versions")?
            .with_no_client_auth()
            .with_single_cert(certificates, key)
            .context("the certificate and the key cannot be used together")?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(ServerConfig {
            rustls: Arc::new(config),
            client_log: client_log.clone(),
        })
    }
}

/// A TCP listener whose connections speak TLS.
///
/// Handshakes run beside each other, so a slow client does not keep others waiting.
pub(crate) struct TlsListener {
    tcp: TcpListener,
    acceptor: TlsAcceptor,
    client_log: Arc<ClientLog>,
    handshakes: JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}

impl TlsListener {
    pub(crate) fn new(tcp: TcpListener, config: ServerConfig) -> Self {
        Self {
            tcp,
            acceptor: TlsAcceptor::from(config.rustls),
            client_log: Arc::new(config.client_log),
            handshakes: JoinSet::new(),
        }
    }

    fn start_handshake(&mut self, stream: TcpStream, peer: SocketAddr) {
        let acceptor = self.acceptor.clone();
        let client_log = Arc::clone(&self.client_log);
        self.handshakes.spawn(async move {
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream)).await {
                Ok(Ok(stream)) => Some((stream, peer)),
                Ok(Err(error)) => {
                    let client = client_log.shown(peer.ip());
                    tracing::debug!(%error, %client, "TLS handshake failed");
                    None
                }
                Err(_) => {
                    let client = client_log.shown(peer.ip());
                    tracing::debug!(%client, "TLS handshake timed out");
                    None
                }
            }
        });
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                accepted = self.tcp.accept() => match accepted {
                    Ok((stream, peer)) => self.start_handshake(stream, peer),
                    Err(error) => pause_after_accept_error(&error).await,
                },
                Some(finished) = self.handshakes.join_next() => {
                    if let Ok(Some(connection)) = finished {
                        return connection;
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

/// An error about one connection needs nothing; any other is logged and followed by a
/// pause, in the hope that whatever ran out comes back.
async fn pause_after_accept_error(error: &io::Error) {
    if matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
    ) {
        return;
    }
    tracing::error!(%error, "accept error");
    tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use axum::serve::Listener as _;
    use tokio::io::AsyncWriteExt as _;
    use tokio::net::{TcpListener, TcpStream};

    use super::{TlsFiles, TlsListener};
    use crate::config::ClientLog;

    /// A log output that the test reads back.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("lock poisoned")
                .extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Captured {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().expect("lock poisoned")).into_owned()
        }
    }

    /// A handshake's line shows the client as `log_client_address` says: with `off`,
    /// nothing of its address.
    #[tokio::test]
    async fn a_failed_handshake_shows_the_client_as_the_log_is_told() {
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
                .expect("a certificate is made");
        let directory = std::env::temp_dir().join(fvoci_model::new_id());
        std::fs::create_dir_all(&directory).expect("a directory is made");
        let files = TlsFiles {
            certificate: directory.join("cert.pem"),
            key: directory.join("key.pem"),
        };
        std::fs::write(&files.certificate, cert.pem()).expect("the certificate is written");
        std::fs::write(&files.key, signing_key.serialize_pem()).expect("the key is written");
        let config = files.load(&ClientLog::Off).expect("the files are read");
        std::fs::remove_dir_all(&directory).expect("the directory is removed");
        let tcp = TcpListener::bind(("127.0.0.1", 0)).await.expect("a port");
        let address = tcp.local_addr().expect("its address");
        let mut listener = TlsListener::new(tcp, config);

        let mut client = TcpStream::connect(address).await.expect("connected");
        client
            .write_all(b"GET / HTTP/1.1\r\n\r\n")
            .await
            .expect("written");
        let failed = async {
            while !captured.text().contains("TLS handshake failed") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), async {
            tokio::select! {
                _ = listener.accept() => panic!("no handshake was made"),
                () = failed => {}
            }
        })
        .await
        .expect("the handshake fails");
        let logged = captured.text();
        assert!(logged.contains("client=-"), "{logged}");
        assert!(!logged.contains("127.0.0.1"), "{logged}");
    }
}

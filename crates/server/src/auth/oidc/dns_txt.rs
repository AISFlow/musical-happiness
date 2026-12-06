//! Minimal RFC 1035 / RFC 6891 DNS TXT lookup client for OIDC verified-domain checks.
//!
//! Queries the host's configured resolvers from `/etc/resolv.conf` using already-normalized
//! ASCII [`EmailDomain`] values, EDNS0 (`OPT`, 4096-byte UDP payload), automatic RFC 1035
//! TCP fallback whenever a UDP response sets the `TC` (truncated) flag, in-answer CNAME
//! chain following, stray UDP TXID filtering, strict packet bounds checking,
//! compression-pointer loop guards, an overall verification deadline, and constant-time
//! token comparison.

mod wire;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use fvoci_model::EmailDomain;
use subtle::ConstantTimeEq as _;
use thiserror::Error;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::Instant;

#[cfg(any(test, feature = "test-util"))]
use std::collections::BTreeMap;
#[cfg(any(test, feature = "test-util"))]
use std::sync::{Arc, RwLock};

use self::wire::{DecodedTxt, QueryEdns, decode_txt_response, encode_txt_query};

const MAX_UDP_PACKET: usize = 4096;
const MAX_TCP_PACKET: usize = 65_535;
const MAX_NAMESERVERS: usize = 3;
/// Per-attempt socket timeout when querying a single nameserver.
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
/// Overall deadline across all nameservers and fallback queries in [`TxtResolver::has_token`].
const VERIFY_TIMEOUT: Duration = Duration::from_secs(8);

/// Why a DNS TXT lookup failed.
#[derive(Debug, Error)]
pub enum TxtLookupError {
    /// Domain name cannot be encoded as a valid ASCII RFC 1035 QNAME.
    #[error("invalid domain name for DNS query")]
    InvalidName,
    /// Reading `/etc/resolv.conf` failed.
    #[error("failed to read /etc/resolv.conf: {0}")]
    ResolvConf(#[source] std::io::Error),
    /// `/etc/resolv.conf` parsed with zero usable nameservers.
    #[error("no system DNS nameserver configured")]
    NoNameserver,
    /// Socket I/O failed while querying the resolver.
    #[error("DNS socket I/O failed: {0}")]
    Io(#[from] std::io::Error),
    /// Resolver did not answer before the timeout.
    #[error("DNS query timed out")]
    Timeout,
    /// Resolver returned a malformed or mismatched packet.
    #[error("malformed DNS response")]
    Malformed,
    /// Resolver returned a non-zero, non-NXDOMAIN status code.
    #[error("DNS server returned error rcode {0}")]
    DnsStatus(u8),
}

#[cfg(any(test, feature = "test-util"))]
type MockRecords = Arc<RwLock<Option<BTreeMap<String, Vec<String>>>>>;

/// Resolves DNS TXT records for domain verification.
#[derive(Debug, Clone, Default)]
pub struct TxtResolver {
    #[cfg(any(test, feature = "test-util"))]
    mock: MockRecords,
}

impl TxtResolver {
    /// Creates a resolver backed by the operating system's `/etc/resolv.conf`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces system DNS lookups with an in-memory TXT record table for tests.
    ///
    /// # Panics
    ///
    /// Panics if the test TXT lock is poisoned.
    #[cfg(any(test, feature = "test-util"))]
    pub fn enable_mock(&self) {
        let mut guard = self.mock.write().expect("dns_txt mock lock poisoned");
        if guard.is_none() {
            *guard = Some(BTreeMap::new());
        }
    }

    /// Sets the TXT records returned for `name` (case-insensitive) in test mock mode.
    ///
    /// # Panics
    ///
    /// Panics if the test TXT lock is poisoned.
    #[cfg(any(test, feature = "test-util"))]
    pub fn set_mock_records(&self, name: &str, records: Vec<String>) {
        let mut guard = self.mock.write().expect("dns_txt mock lock poisoned");
        let table = guard.get_or_insert_with(BTreeMap::new);
        table.insert(name.trim_end_matches('.').to_ascii_lowercase(), records);
    }

    /// Checks whether `_fvoci-sso.<domain>` or `<domain>` publishes a TXT record matching
    /// `expected_token` using constant-time comparison, bounded by an overall deadline.
    ///
    /// # Errors
    ///
    /// Returns [`TxtLookupError`] if every attempted DNS lookup failed or the overall
    /// verification deadline elapsed.
    pub async fn has_token(
        &self,
        domain: &EmailDomain,
        expected_token: &str,
    ) -> Result<bool, TxtLookupError> {
        tokio::time::timeout(VERIFY_TIMEOUT, self.has_token_inner(domain, expected_token))
            .await
            .map_err(|_| TxtLookupError::Timeout)?
    }

    async fn has_token_inner(
        &self,
        domain: &EmailDomain,
        expected_token: &str,
    ) -> Result<bool, TxtLookupError> {
        let prefixed = domain.txt_record_name();
        let mut last_err = None;
        for name in [prefixed.as_str(), domain.as_str()] {
            match self.txt_records(name).await {
                Ok(records) if contains_token(&records, expected_token) => return Ok(true),
                Ok(_) => {}
                Err(error) => last_err = Some(error),
            }
        }
        match last_err {
            Some(error) => Err(error),
            None => Ok(false),
        }
    }

    /// Fetches all UTF-8 TXT records published for an ASCII DNS owner `name`.
    ///
    /// # Errors
    ///
    /// Returns [`TxtLookupError`] if no resolver answered cleanly.
    pub async fn txt_records(&self, name: &str) -> Result<Vec<String>, TxtLookupError> {
        #[cfg(any(test, feature = "test-util"))]
        if let Some(records) = self.mock_lookup(name) {
            return Ok(records);
        }
        let servers = system_nameservers().await?;
        query_servers(&servers, name, QUERY_TIMEOUT).await
    }

    #[cfg(any(test, feature = "test-util"))]
    fn mock_lookup(&self, name: &str) -> Option<Vec<String>> {
        let guard = self.mock.read().expect("dns_txt mock lock poisoned");
        let table = guard.as_ref()?;
        let key = name.trim_end_matches('.').to_ascii_lowercase();
        Some(table.get(&key).cloned().unwrap_or_default())
    }
}

async fn query_servers(
    servers: &[SocketAddr],
    name: &str,
    timeout: Duration,
) -> Result<Vec<String>, TxtLookupError> {
    let mut last_err = TxtLookupError::NoNameserver;
    for &server in servers.iter().take(MAX_NAMESERVERS) {
        match query_server(server, name, timeout).await {
            Ok(records) => return Ok(records),
            Err(error) => last_err = error,
        }
    }
    Err(last_err)
}

fn contains_token(records: &[String], expected: &str) -> bool {
    let expected_bytes = expected.as_bytes();
    records
        .iter()
        .any(|record| bool::from(record.trim().as_bytes().ct_eq(expected_bytes)))
}

async fn system_nameservers() -> Result<Vec<SocketAddr>, TxtLookupError> {
    let text = tokio::fs::read_to_string("/etc/resolv.conf")
        .await
        .map_err(TxtLookupError::ResolvConf)?;
    let servers = parse_resolv_conf(&text);
    if servers.is_empty() {
        Err(TxtLookupError::NoNameserver)
    } else {
        Ok(servers)
    }
}

fn parse_resolv_conf(text: &str) -> Vec<SocketAddr> {
    let mut servers = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.split(['#', ';']).next().unwrap_or_default().trim();
        let mut parts = line.split_whitespace();
        if parts.next() != Some("nameserver") {
            continue;
        }
        let Some(raw_ip) = parts.next() else {
            continue;
        };
        let ip_str = raw_ip.split('%').next().unwrap_or(raw_ip);
        if let Ok(ip) = ip_str.parse::<IpAddr>() {
            servers.push(SocketAddr::new(ip, 53));
        }
    }
    servers
}

/// Sends an RFC 1035 / EDNS0 TXT query over UDP and transparently retries over TCP
/// whenever the resolver returns `TC=1` (truncated).
async fn query_server(
    server: SocketAddr,
    ascii_name: &str,
    timeout: Duration,
) -> Result<Vec<String>, TxtLookupError> {
    match query_udp(server, ascii_name, timeout).await? {
        DecodedTxt::Complete(records) => Ok(records),
        DecodedTxt::Truncated => query_tcp(server, ascii_name, timeout).await,
    }
}

async fn query_udp(
    server: SocketAddr,
    ascii_name: &str,
    timeout: Duration,
) -> Result<DecodedTxt, TxtLookupError> {
    let txid = random_txid();
    let packet = encode_txt_query(txid, ascii_name, QueryEdns::Enabled)?;
    let bind_addr: SocketAddr = match server {
        SocketAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        SocketAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let socket = UdpSocket::bind(bind_addr).await?;
    socket.connect(server).await?;
    socket.send(&packet).await?;
    let deadline = Instant::now() + timeout;
    let mut buf = vec![0_u8; MAX_UDP_PACKET];
    loop {
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return Err(TxtLookupError::Timeout);
        };
        let len = tokio::time::timeout(remaining, socket.recv(&mut buf))
            .await
            .map_err(|_| TxtLookupError::Timeout)??;
        let received = &buf[..len];
        if received.len() < 2 || u16::from_be_bytes([received[0], received[1]]) != txid {
            // Ignore stray or mismatched-TXID datagrams until the per-attempt deadline.
            continue;
        }
        return decode_txt_response(received, txid, ascii_name);
    }
}

async fn query_tcp(
    server: SocketAddr,
    ascii_name: &str,
    timeout: Duration,
) -> Result<Vec<String>, TxtLookupError> {
    let txid = random_txid();
    let packet = encode_txt_query(txid, ascii_name, QueryEdns::Disabled)?;
    let query_len = u16::try_from(packet.len()).map_err(|_| TxtLookupError::InvalidName)?;
    let response = tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect(server).await?;
        stream.write_all(&query_len.to_be_bytes()).await?;
        stream.write_all(&packet).await?;
        let mut len_buf = [0_u8; 2];
        stream.read_exact(&mut len_buf).await?;
        let resp_len = usize::from(u16::from_be_bytes(len_buf));
        if !(12..=MAX_TCP_PACKET).contains(&resp_len) {
            return Err(TxtLookupError::Malformed);
        }
        let mut buf = vec![0_u8; resp_len];
        stream.read_exact(&mut buf).await?;
        Ok::<Vec<u8>, TxtLookupError>(buf)
    })
    .await
    .map_err(|_| TxtLookupError::Timeout)??;
    match decode_txt_response(&response, txid, ascii_name)? {
        DecodedTxt::Complete(records) => Ok(records),
        DecodedTxt::Truncated => Err(TxtLookupError::Malformed),
    }
}

fn random_txid() -> u16 {
    let mut bytes = [0_u8; 2];
    getrandom::fill(&mut bytes).expect("OS RNG supplies bytes");
    u16::from_be_bytes(bytes)
}

#[cfg(test)]
mod tests;

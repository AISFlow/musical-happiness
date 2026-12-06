//! Minimal RFC 1035 / RFC 6891 DNS TXT lookup client for OIDC verified-domain checks.
//!
//! Queries the host's configured resolvers from `/etc/resolv.conf` with UTS #46 IDNA ASCII
//! normalization, EDNS0 (`OPT`, 4096-byte UDP payload), automatic RFC 1035 TCP fallback
//! whenever a UDP response sets the `TC` (truncated) flag, strict packet bounds checking,
//! compression-pointer loop guards, and constant-time token comparison.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use fvoci_model::txt_record_name;
use reqwest::Url;
use subtle::ConstantTimeEq as _;
use thiserror::Error;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpStream, UdpSocket};

#[cfg(any(test, feature = "test-util"))]
use std::collections::BTreeMap;
#[cfg(any(test, feature = "test-util"))]
use std::sync::{Arc, RwLock};

/// DNS wire constants (RFC 1035 / RFC 6891) and safety bounds.
const CLASS_IN: u16 = 1;
const TYPE_TXT: u16 = 16;
const TYPE_OPT: u16 = 41;
const FLAG_QR: u16 = 0x8000;
const FLAG_TC: u16 = 0x0200;
const RCODE_MASK: u16 = 0x000F;
const MAX_POINTER_JUMPS: usize = 16;
const MAX_NAME_LEN: usize = 255;
const EDNS0_UDP_PAYLOAD: u16 = 4096;
const MAX_UDP_PACKET: usize = 4096;
const MAX_TCP_PACKET: usize = 65_535;
const MAX_NAMESERVERS: usize = 3;
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);

/// Why a DNS TXT lookup failed.
#[derive(Debug, Error)]
pub enum TxtLookupError {
    /// Domain name cannot be normalized or encoded as a valid RFC 1035 QNAME.
    #[error("invalid domain name for DNS query")]
    InvalidName,
    /// No nameserver could be read from `/etc/resolv.conf`.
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
    /// `expected_token` using constant-time comparison.
    ///
    /// # Errors
    ///
    /// Returns [`TxtLookupError`] if every attempted DNS lookup failed.
    pub async fn has_token(
        &self,
        domain: &str,
        expected_token: &str,
    ) -> Result<bool, TxtLookupError> {
        let prefixed = txt_record_name(domain);
        let mut last_err = None;
        for name in [prefixed.as_str(), domain] {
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

    /// Fetches all UTF-8 TXT records published for `name`.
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
        let mut last_err = TxtLookupError::NoNameserver;
        for server in servers.into_iter().take(MAX_NAMESERVERS) {
            match query_server(server, name, QUERY_TIMEOUT).await {
                Ok(records) => return Ok(records),
                Err(error) => last_err = error,
            }
        }
        Err(last_err)
    }

    #[cfg(any(test, feature = "test-util"))]
    fn mock_lookup(&self, name: &str) -> Option<Vec<String>> {
        let guard = self.mock.read().expect("dns_txt mock lock poisoned");
        let table = guard.as_ref()?;
        let key = name.trim_end_matches('.').to_ascii_lowercase();
        Some(table.get(&key).cloned().unwrap_or_default())
    }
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
        .map_err(|_| TxtLookupError::NoNameserver)?;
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

/// Normalizes a DNS owner name to IDNA ASCII (UTS #46 Punycode), preserving any leading
/// underscore-prefixed verification labels such as `_fvoci-sso.`.
fn to_ascii_name(name: &str) -> Result<String, TxtLookupError> {
    let trimmed = name.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        return Err(TxtLookupError::InvalidName);
    }
    let mut underscore_prefix = Vec::new();
    let mut rest_labels = Vec::new();
    for label in trimmed.split('.') {
        if rest_labels.is_empty() && label.starts_with('_') {
            if label.len() > 63
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(TxtLookupError::InvalidName);
            }
            underscore_prefix.push(label.to_ascii_lowercase());
        } else {
            rest_labels.push(label);
        }
    }
    if rest_labels.is_empty() {
        return Err(TxtLookupError::InvalidName);
    }
    let host_part = rest_labels.join(".");
    let parsed =
        Url::parse(&format!("https://{host_part}/")).map_err(|_| TxtLookupError::InvalidName)?;
    let ascii_host = parsed
        .host_str()
        .filter(|h| !h.is_empty() && h.parse::<IpAddr>().is_err() && !h.starts_with('['))
        .ok_or(TxtLookupError::InvalidName)?;
    let combined = if underscore_prefix.is_empty() {
        ascii_host.to_owned()
    } else {
        format!("{}.{ascii_host}", underscore_prefix.join("."))
    };
    if combined.len() > 253 {
        return Err(TxtLookupError::InvalidName);
    }
    Ok(combined)
}

#[derive(Debug, PartialEq, Eq)]
enum DecodedTxt {
    Complete(Vec<String>),
    Truncated,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QueryEdns {
    Enabled,
    Disabled,
}

/// Sends an RFC 1035 / EDNS0 TXT query over UDP and transparently retries over TCP
/// whenever the resolver returns `TC=1` (truncated).
async fn query_server(
    server: SocketAddr,
    name: &str,
    timeout: Duration,
) -> Result<Vec<String>, TxtLookupError> {
    let ascii_name = to_ascii_name(name)?;
    match query_udp(server, &ascii_name, timeout).await? {
        DecodedTxt::Complete(records) => Ok(records),
        DecodedTxt::Truncated => query_tcp(server, &ascii_name, timeout).await,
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
    let mut buf = vec![0_u8; MAX_UDP_PACKET];
    let len = tokio::time::timeout(timeout, socket.recv(&mut buf))
        .await
        .map_err(|_| TxtLookupError::Timeout)??;
    decode_txt_response(&buf[..len], txid, ascii_name)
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

fn encode_txt_query(
    txid: u16,
    ascii_name: &str,
    edns: QueryEdns,
) -> Result<Vec<u8>, TxtLookupError> {
    let trimmed = ascii_name.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > 253 {
        return Err(TxtLookupError::InvalidName);
    }
    let with_opt = edns == QueryEdns::Enabled;
    let arcount: u16 = u16::from(with_opt);
    let mut packet = Vec::with_capacity(12 + trimmed.len() + 6 + if with_opt { 11 } else { 0 });
    packet.extend_from_slice(&txid.to_be_bytes());
    packet.extend_from_slice(&0x0100_u16.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&arcount.to_be_bytes());
    for label in trimmed.split('.') {
        let len = u8::try_from(label.len()).map_err(|_| TxtLookupError::InvalidName)?;
        if len == 0 || len > 63 || !label.is_ascii() {
            return Err(TxtLookupError::InvalidName);
        }
        packet.push(len);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&TYPE_TXT.to_be_bytes());
    packet.extend_from_slice(&CLASS_IN.to_be_bytes());
    if with_opt {
        packet.push(0); // Root owner name for OPT pseudo-RR (RFC 6891).
        packet.extend_from_slice(&TYPE_OPT.to_be_bytes());
        packet.extend_from_slice(&EDNS0_UDP_PAYLOAD.to_be_bytes());
        packet.extend_from_slice(&0_u32.to_be_bytes());
        packet.extend_from_slice(&0_u16.to_be_bytes());
    }
    Ok(packet)
}

fn decode_txt_response(
    packet: &[u8],
    expected_txid: u16,
    expected_name: &str,
) -> Result<DecodedTxt, TxtLookupError> {
    if packet.len() < 12 {
        return Err(TxtLookupError::Malformed);
    }
    let txid = read_u16(packet, 0)?;
    let flags = read_u16(packet, 2)?;
    if txid != expected_txid || (flags & FLAG_QR) == 0 {
        return Err(TxtLookupError::Malformed);
    }
    if (flags & FLAG_TC) != 0 {
        return Ok(DecodedTxt::Truncated);
    }
    let rcode = u8::try_from(flags & RCODE_MASK).unwrap_or(0);
    if rcode == 3 {
        return Ok(DecodedTxt::Complete(Vec::new()));
    }
    if rcode != 0 {
        return Err(TxtLookupError::DnsStatus(rcode));
    }
    let qdcount = usize::from(read_u16(packet, 4)?);
    let ancount = usize::from(read_u16(packet, 6)?);
    let mut offset = 12;
    for _ in 0..qdcount {
        let (_, next) = read_name(packet, offset)?;
        offset = next.checked_add(4).ok_or(TxtLookupError::Malformed)?;
        if offset > packet.len() {
            return Err(TxtLookupError::Malformed);
        }
    }
    let target = expected_name.trim_end_matches('.');
    let mut records = Vec::new();
    for _ in 0..ancount {
        let (owner, next) = read_name(packet, offset)?;
        let rtype = read_u16(packet, next)?;
        let rclass = read_u16(packet, next + 2)?;
        let rdlength = usize::from(read_u16(packet, next + 8)?);
        let rdata_start = next.checked_add(10).ok_or(TxtLookupError::Malformed)?;
        let rdata_end = rdata_start
            .checked_add(rdlength)
            .ok_or(TxtLookupError::Malformed)?;
        if rdata_end > packet.len() {
            return Err(TxtLookupError::Malformed);
        }
        if rtype == TYPE_TXT
            && rclass == CLASS_IN
            && owner.eq_ignore_ascii_case(target)
            && let Some(txt) = parse_txt_rdata(&packet[rdata_start..rdata_end])?
        {
            records.push(txt);
        }
        offset = rdata_end;
    }
    Ok(DecodedTxt::Complete(records))
}

fn read_u16(packet: &[u8], offset: usize) -> Result<u16, TxtLookupError> {
    let slice = packet
        .get(offset..offset + 2)
        .ok_or(TxtLookupError::Malformed)?;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_name(packet: &[u8], start: usize) -> Result<(String, usize), TxtLookupError> {
    let mut labels = Vec::new();
    let mut total_len = 0_usize;
    let mut pos = start;
    let mut next_after = None;
    let mut jumps = 0_usize;
    loop {
        let len_byte = *packet.get(pos).ok_or(TxtLookupError::Malformed)?;
        if len_byte == 0 {
            let end = next_after.unwrap_or(pos + 1);
            return Ok((labels.join("."), end));
        }
        match len_byte & 0xC0 {
            0xC0 => {
                let second = *packet.get(pos + 1).ok_or(TxtLookupError::Malformed)?;
                let target = usize::from(u16::from_be_bytes([len_byte & 0x3F, second]));
                if target >= packet.len() || jumps >= MAX_POINTER_JUMPS {
                    return Err(TxtLookupError::Malformed);
                }
                if next_after.is_none() {
                    next_after = Some(pos + 2);
                }
                pos = target;
                jumps += 1;
            }
            0x00 => {
                let len = usize::from(len_byte);
                let label_start = pos + 1;
                let label_end = label_start + len;
                let bytes = packet
                    .get(label_start..label_end)
                    .ok_or(TxtLookupError::Malformed)?;
                total_len += len + 1;
                if total_len > MAX_NAME_LEN {
                    return Err(TxtLookupError::Malformed);
                }
                let label = std::str::from_utf8(bytes).map_err(|_| TxtLookupError::Malformed)?;
                labels.push(label.to_owned());
                pos = label_end;
            }
            _ => return Err(TxtLookupError::Malformed),
        }
    }
}

fn parse_txt_rdata(rdata: &[u8]) -> Result<Option<String>, TxtLookupError> {
    let mut combined = Vec::with_capacity(rdata.len());
    let mut pos = 0;
    while pos < rdata.len() {
        let len = usize::from(rdata[pos]);
        let start = pos + 1;
        let end = start + len;
        let chunk = rdata.get(start..end).ok_or(TxtLookupError::Malformed)?;
        combined.extend_from_slice(chunk);
        pos = end;
    }
    Ok(String::from_utf8(combined).ok())
}

#[cfg(test)]
mod tests;

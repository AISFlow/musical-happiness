//! The container's readiness probe: `GET /health` on the address the lane listens on.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

/// How long the probe waits for the lane, connecting and reading together.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The most of the answer the probe reads while it looks for the end of the status line.
const MAX_STATUS_LINE: usize = 512;

/// Where to probe a lane bound to `bind`: that address as it is (a link-local one with its
/// interface), or the loopback of its family when the lane listens on every address of it.
pub fn probe_address(bind: SocketAddr) -> SocketAddr {
    let loopback = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        _ => return bind,
    };
    SocketAddr::new(loopback, bind.port())
}

/// Sends `GET /health` to the lane bound to `bind` and succeeds when it answers 200.
///
/// # Errors
///
/// Fails when the lane cannot be reached or does not finish its status line within
/// [`PROBE_TIMEOUT`], or answers with another status.
pub fn check_ready(bind: SocketAddr) -> Result<()> {
    let address = probe_address(bind);
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let mut stream = TcpStream::connect_timeout(&address, PROBE_TIMEOUT)
        .with_context(|| format!("connecting {address}"))?;
    stream.set_write_timeout(Some(PROBE_TIMEOUT))?;
    stream.write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let status = read_status_line(&mut stream, deadline)?;
    if status.starts_with("HTTP/1.1 200 ") || status.starts_with("HTTP/1.0 200 ") {
        return Ok(());
    }
    bail!("health check returned unexpected status: {status}")
}

/// Reads until the status line's CRLF, within `deadline` and [`MAX_STATUS_LINE`] bytes.
fn read_status_line(stream: &mut TcpStream, deadline: Instant) -> Result<String> {
    let mut head: Vec<u8> = Vec::with_capacity(MAX_STATUS_LINE);
    let mut buffer = [0_u8; 128];
    loop {
        if let Some(end) = head.windows(2).position(|pair| pair == b"\r\n") {
            head.truncate(end);
            return String::from_utf8(head).context("non-UTF-8 status line");
        }
        if head.len() >= MAX_STATUS_LINE {
            bail!("no status line in the first {MAX_STATUS_LINE} bytes");
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            bail!("timed out before the status line ended");
        }
        stream.set_read_timeout(Some(left))?;
        // Never past the limit: a CRLF after byte MAX_STATUS_LINE is not seen, however the
        // answer is split.
        let room = (MAX_STATUS_LINE - head.len()).min(buffer.len());
        let read = stream
            .read(&mut buffer[..room])
            .context("reading the status line")?;
        if read == 0 {
            bail!("connection closed before the status line ended");
        }
        head.extend_from_slice(&buffer[..read]);
    }
}

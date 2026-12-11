//! HTTP/1.1 read and written by hand on a loopback socket, for the tests of the
//! providers' clients: no HTTP framework type enters the logic layer.

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The value of the header `wanted` in the request or response `head`, if it has one.
pub(crate) fn find_header(head: &str, wanted: &str) -> Option<String> {
    head.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(wanted)
            .then(|| value.trim().to_owned())
    })
}

pub(crate) async fn read_request(
    socket: &mut tokio::net::TcpStream,
) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let body_at = loop {
        let n = socket.read(&mut buf).await?;
        if n == 0 {
            return Ok(None);
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..body_at]).into_owned();
    let content_len = find_header(&head, "content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    while raw.len() < body_at + content_len {
        let n = socket.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    Ok(Some((
        head,
        raw[body_at..raw.len().min(body_at + content_len)].to_vec(),
    )))
}

/// Writes `response`; a client that closed the connection before reading all of it is
/// what a test of an answer cut off by the client expects, not a failure of the mock.
pub(crate) async fn write_response(
    socket: &mut tokio::net::TcpStream,
    response: &str,
) -> std::io::Result<()> {
    let written = async {
        socket.write_all(response.as_bytes()).await?;
        socket.flush().await
    };
    match written.await {
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) =>
        {
            Ok(())
        }
        other => other,
    }
}

pub(crate) fn http_json(status: &str, extra_headers: &str, payload: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra_headers}\
         content-length: {}\r\nconnection: close\r\n\r\n{payload}",
        payload.len()
    )
}

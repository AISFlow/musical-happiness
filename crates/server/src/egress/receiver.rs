//! A receiver on a loopback port for the tests of what the server sends out: it keeps
//! every request it is sent, and answers each as its table says for the path, in
//! HTTP/1.1 written by hand, so that the tests of the guard name no HTTP framework.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// How a request is answered.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Answer {
    /// This status, with no body.
    Status(u16),
    /// This redirect status, to this location.
    Redirect(u16, &'static str),
    /// Nothing, for longer than any test waits.
    Late,
    /// `200` with this `Content-Type` and this body.
    Body(&'static str, &'static [u8]),
    /// `200` with this header besides, and this body.
    BodyWith(&'static str, &'static [u8]),
    /// `200` and a body that never ends, in chunks of a kilobyte (no length said).
    Endless,
    /// `200` with this JSON body, after this long.
    Slow(Duration, &'static [u8]),
}

/// One request the receiver heard.
#[derive(Debug, Clone)]
pub(crate) struct Heard {
    pub(crate) path: String,
    /// Its headers, their names in lower case.
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Vec<u8>,
}

impl Heard {
    /// The value of the header `name` (lower case).
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(heard, _)| heard == name)
            .map(|(_, value)| value.as_str())
    }
}

/// The receiver: where it listens, and what it heard.
#[derive(Debug, Clone)]
pub(crate) struct Receiver {
    pub(crate) port: u16,
    heard: Arc<Mutex<Vec<Heard>>>,
}

impl Receiver {
    /// Starts one that answers a request for a path as `answer` says.
    pub(crate) async fn start(answer: fn(&str) -> Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let heard: Arc<Mutex<Vec<Heard>>> = Arc::default();
        let keeping = Arc::clone(&heard);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let keeping = Arc::clone(&keeping);
                tokio::spawn(async move { serve(stream, answer, &keeping).await });
            }
        });
        Self { port, heard }
    }

    /// What it heard so far.
    pub(crate) fn heard(&self) -> Vec<Heard> {
        self.heard.lock().expect("the receiver").clone()
    }

    /// How many requests for `path` it heard.
    pub(crate) fn count(&self, path: &str) -> usize {
        self.heard()
            .iter()
            .filter(|heard| heard.path == path)
            .count()
    }
}

/// Reads one request from `stream`, keeps it, and answers it.
async fn serve(mut stream: TcpStream, answer: fn(&str) -> Answer, heard: &Mutex<Vec<Heard>>) {
    let mut read = Vec::new();
    let mut buffer = [0_u8; 4096];
    let ends = loop {
        if let Some(at) = read.windows(4).position(|four| four == b"\r\n\r\n") {
            break at;
        }
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(count) => read.extend_from_slice(&buffer[..count]),
        }
    };
    let text = String::from_utf8_lossy(&read[..ends]).into_owned();
    let mut lines = text.split("\r\n");
    let path = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .unwrap_or_default()
        .to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = read[ends + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(count) => body.extend_from_slice(&buffer[..count]),
        }
    }
    let answered = answer(&path);
    heard.lock().expect("the receiver").push(Heard {
        path,
        headers,
        body,
    });
    let answered = match answered {
        Answer::Slow(after, body) => {
            tokio::time::sleep(after).await;
            Answer::Body("application/json", body)
        }
        other => other,
    };
    let written = match answered {
        Answer::Body(content_type, body) => {
            let opening = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(opening.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.shutdown().await;
            return;
        }
        Answer::BodyWith(header, body) => {
            let opening = format!(
                "HTTP/1.1 200 OK\r\n{header}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(opening.as_bytes()).await;
            let _ = stream.write_all(body).await;
            let _ = stream.shutdown().await;
            return;
        }
        Answer::Endless => {
            let opening = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(opening.as_bytes()).await;
            let mut chunk = b"400\r\n".to_vec();
            chunk.extend_from_slice(&[b'a'; 1024]);
            chunk.extend_from_slice(b"\r\n");
            while stream.write_all(&chunk).await.is_ok() {}
            return;
        }
        Answer::Status(status) => format!("HTTP/1.1 {status} -\r\n"),
        Answer::Redirect(status, location) => {
            format!("HTTP/1.1 {status} -\r\nlocation: {location}\r\n")
        }
        Answer::Late | Answer::Slow(..) => {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return;
        }
    };
    let written = format!("{written}content-length: 0\r\nconnection: close\r\n\r\n");
    let _ = stream.write_all(written.as_bytes()).await;
    let _ = stream.shutdown().await;
}

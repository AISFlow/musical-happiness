//! The container's readiness probe (no models; runs in CI).

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, SocketAddrV6, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use fvoci_ocr_lane::ready::{check_ready, probe_address};

/// Accepts the probe and checks that it asks for `GET /health`.
fn accept_health_request(listener: &TcpListener) -> TcpStream {
    let (mut stream, _) = listener.accept().expect("accept the probe");
    let mut request = Vec::new();
    let mut buffer = [0_u8; 256];
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let read = stream.read(&mut buffer).expect("read the request");
        assert_ne!(read, 0, "the request ends before its headers do");
        request.extend_from_slice(&buffer[..read]);
    }
    let request = String::from_utf8(request).expect("the request is text");
    assert_eq!(
        request.lines().next(),
        Some("GET /health HTTP/1.1"),
        "the probe asks for the lane's health"
    );
    stream
}

/// Serves one connection: checks the request, then answers `status` in two writes, split
/// inside the status line.
fn serve_once(listener: TcpListener, status: &'static str) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut stream = accept_health_request(&listener);
        let answer = format!("{status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        let (first, rest) = answer.split_at(10);
        stream.write_all(first.as_bytes()).expect("write");
        stream.flush().expect("flush");
        thread::sleep(Duration::from_millis(100));
        stream.write_all(rest.as_bytes()).expect("write");
    })
}

#[test]
fn a_wildcard_bind_is_probed_on_its_familys_loopback() {
    let cases = [
        ("0.0.0.0:8090", "127.0.0.1:8090"),
        ("[::]:8090", "[::1]:8090"),
        ("10.0.0.5:8090", "10.0.0.5:8090"),
        ("[::1]:9000", "[::1]:9000"),
        // A link-local address keeps its interface: only a wildcard is replaced.
        ("[fe80::1%2]:8090", "[fe80::1%2]:8090"),
    ];
    for (bind, probed) in cases {
        let bind: SocketAddr = bind.parse().expect("bind parses");
        let probed: SocketAddr = probed.parse().expect("address parses");
        assert_eq!(probe_address(bind), probed, "{bind}");
    }
    let SocketAddr::V6(link_local) = probe_address("[fe80::1%2]:8090".parse().expect("parses"))
    else {
        panic!("a v6 address stays v6");
    };
    assert_eq!(
        SocketAddrV6::scope_id(&link_local),
        2,
        "the scope id is kept"
    );
}

#[test]
fn a_status_line_past_its_limit_is_refused_however_it_arrives() {
    // 511 bytes of status line and its CRLF end at byte 513, one past the limit of 512.
    // Sent as 500 bytes and then 13, the old reader took all 13 at once and found the CRLF.
    let line = format!("HTTP/1.1 200 {}", "x".repeat(511 - 13));
    assert_eq!(line.len(), 511);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("address");
    let server = thread::spawn(move || {
        let mut stream = accept_health_request(&listener);
        let answer = format!("{line}\r\n");
        let (first, rest) = answer.split_at(500);
        stream.write_all(first.as_bytes()).expect("write");
        stream.flush().expect("flush");
        thread::sleep(Duration::from_millis(200));
        // The probe may have given up and closed: a failed write is its refusal.
        let _late = stream.write_all(rest.as_bytes());
    });
    assert!(
        check_ready(address).is_err(),
        "a status line ending past 512 bytes is refused"
    );
    server.join().expect("server");
}

#[test]
fn a_status_line_that_arrives_in_two_writes_is_read_whole() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("address");
    let server = serve_once(listener, "HTTP/1.1 200 OK");
    check_ready(address).expect("a split 200 is healthy");
    server.join().expect("server");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let address = listener.local_addr().expect("address");
    let server = serve_once(listener, "HTTP/1.1 503 Service Unavailable");
    assert!(check_ready(address).is_err(), "a 503 is not healthy");
    server.join().expect("server");
}

#[test]
fn a_lane_on_ipv6_loopback_is_probed_there() {
    let Ok(listener) = TcpListener::bind("[::1]:0") else {
        eprintln!("no IPv6 loopback on this host; nothing to probe");
        return;
    };
    let port = listener.local_addr().expect("address").port();
    let server = serve_once(listener, "HTTP/1.1 200 OK");
    check_ready(SocketAddr::from(([0_u16; 8], port))).expect("[::] is probed on [::1]");
    server.join().expect("server");
}

//! The container's readiness probe (no models; runs in CI).

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener};
use std::thread;
use std::time::Duration;

use fvoci_ocr_lane::ready::{check_ready, probe_address};

/// Serves one connection: reads the request, then answers `status` in two writes, split
/// inside the status line.
fn serve_once(listener: TcpListener, status: &'static str) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept the probe");
        let mut request = [0_u8; 512];
        let _read = stream.read(&mut request).expect("read the request");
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
    ];
    for (bind, probed) in cases {
        let bind: SocketAddr = bind.parse().expect("bind parses");
        let probed: SocketAddr = probed.parse().expect("address parses");
        assert_eq!(probe_address(bind), probed, "{bind}");
    }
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

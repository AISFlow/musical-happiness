//! The reader's fetches, against a receiver on a loopback port: a redirect is held to
//! what the first address is and its refused target is never asked, the redirects and
//! the body are bounded, the deadline holds, nothing is sent that a browser would send
//! of a person (cookies, credentials, a referrer), and a host whose name resolves to an
//! address that is not public is never connected to.

mod feeds;
mod pages;

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use reqwest::Url;

use super::fetch::{Fetch, FetchError, ReaderClient};
use super::target::{TargetRefusal, first_target};
use crate::egress::receiver::{Answer, Receiver};
use crate::egress::{Addresses, CheckedResolver, Refusal};

fn client(addresses: Addresses) -> ReaderClient {
    ReaderClient::with_resolver(CheckedResolver::new(addresses), addresses)
        .expect("a client")
        .ending_within(Duration::from_secs(2))
}

fn at(receiver: &Receiver, path: &str) -> Url {
    Url::parse(&format!("http://127.0.0.1:{}{path}", receiver.port)).expect("a URL")
}

async fn fetch(client: &ReaderClient, url: Url) -> Result<Fetch, FetchError> {
    client.fetch(url, "text/html", ("", "")).await
}

fn answer(path: &str) -> Answer {
    match path {
        "/page" => Answer::Body("text/html; charset=utf-8", b"<p>hello</p>"),
        "/one" => Answer::Redirect(302, "/two"),
        "/two" => Answer::Redirect(301, "/three"),
        "/three" => Answer::Redirect(307, "/page"),
        "/four" => Answer::Redirect(308, "/one"),
        "/credentials" => Answer::Redirect(302, "http://user:secret@127.0.0.1:9/target"),
        "/ftp" => Answer::Redirect(302, "ftp://127.0.0.1/target"),
        "/file" => Answer::Redirect(302, "file:///etc/passwd"),
        "/script" => Answer::Redirect(302, "javascript:alert(1)"),
        "/endless" => Answer::Endless,
        "/late" => Answer::Late,
        "/gzip" => Answer::BodyWith("content-encoding: gzip", b"\x1f\x8b"),
        "/multi-encoding" => Answer::BodyWith(
            "content-encoding: identity\r\ncontent-encoding: gzip",
            b"\x1f\x8b",
        ),
        "/comma-encoding" => Answer::BodyWith("content-encoding: identity, br", b"raw"),
        "/missing" => Answer::Status(404),
        "/same" => Answer::Status(304),
        _ => Answer::Status(500),
    }
}

#[tokio::test]
async fn redirects_are_followed_three_times_and_no_more() {
    let receiver = Receiver::start(answer).await;
    let client = client(Addresses::Any);
    let Ok(Fetch::Fetched(fetched)) = fetch(&client, at(&receiver, "/one")).await else {
        panic!("three redirects are followed");
    };
    assert_eq!(
        fetched.url.path(),
        "/page",
        "the address after the redirects"
    );
    assert_eq!(fetched.body, b"<p>hello</p>");
    let refused = fetch(&client, at(&receiver, "/four"))
        .await
        .expect_err("four are too many");
    assert_eq!(refused, FetchError::Redirects);
    assert_eq!(
        receiver.count("/page"),
        1,
        "the page after a fourth redirect is never asked"
    );
}

#[tokio::test]
async fn a_redirect_to_a_target_that_is_refused_is_never_followed() {
    let receiver = Receiver::start(answer).await;
    let client = client(Addresses::Any);
    for (path, refusal) in [
        ("/credentials", Refusal::Credentials),
        ("/ftp", Refusal::NotHttps),
        ("/file", Refusal::NoHost),
        ("/script", Refusal::NoHost),
    ] {
        let refused = fetch(&client, at(&receiver, path)).await.expect_err(path);
        assert_eq!(
            refused,
            FetchError::Target(TargetRefusal::Refused(refusal)),
            "{path}"
        );
    }
    assert_eq!(
        receiver.count("/target"),
        0,
        "the refused target is never asked"
    );
}

#[tokio::test]
async fn a_name_that_resolves_to_an_address_that_is_not_public_is_never_reached() {
    let receiver = Receiver::start(answer).await;
    let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let resolver = CheckedResolver::answering(Addresses::PublicOnly, move |_| vec![loopback]);
    let client = ReaderClient::with_resolver(resolver, Addresses::PublicOnly).expect("a client");
    let url = first_target(
        &format!("https://intranet.example:{}/page", receiver.port),
        Addresses::PublicOnly,
    )
    .expect("a name is fetched if what it resolves to is public");
    let refused = fetch(&client, url)
        .await
        .expect_err("its address is not public");
    assert_eq!(
        refused,
        FetchError::Target(TargetRefusal::Refused(Refusal::NotPublic))
    );
    assert!(receiver.heard().is_empty(), "nothing reached the receiver");
}

#[tokio::test]
async fn the_body_and_the_time_are_bounded() {
    let receiver = Receiver::start(answer).await;
    let client = client(Addresses::Any);
    let refused = fetch(&client, at(&receiver, "/endless"))
        .await
        .expect_err("too large");
    assert_eq!(refused, FetchError::TooLarge);
    let started = tokio::time::Instant::now();
    let refused = fetch(&client, at(&receiver, "/late"))
        .await
        .expect_err("too late");
    assert_eq!(refused, FetchError::Timeout);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the deadline holds"
    );
    let refused = fetch(&client, at(&receiver, "/gzip"))
        .await
        .expect_err("compressed");
    assert_eq!(refused, FetchError::Encoded);
    for path in ["/multi-encoding", "/comma-encoding"] {
        let refused = fetch(&client, at(&receiver, path)).await.expect_err(path);
        assert_eq!(refused, FetchError::Encoded, "{path}");
    }
    let refused = fetch(&client, at(&receiver, "/missing"))
        .await
        .expect_err("an error");
    assert_eq!((refused, refused.code()), (FetchError::Status(404), "gone"));
}

#[tokio::test]
async fn nothing_of_a_person_is_sent_and_validators_are() {
    let receiver = Receiver::start(answer).await;
    let client = client(Addresses::Any);
    fetch(&client, at(&receiver, "/one"))
        .await
        .expect("fetched");
    for heard in receiver.heard() {
        for header in ["cookie", "authorization", "referer", "proxy-authorization"] {
            assert_eq!(heard.header(header), None, "{header} on {}", heard.path);
        }
        assert_eq!(heard.header("accept-encoding"), Some("identity"));
    }
    let same = client
        .fetch(
            at(&receiver, "/same"),
            "application/rss+xml",
            ("\"v1\"", "Tue, 01 Dec 2026 00:00:00 GMT"),
        )
        .await
        .expect("answered");
    assert!(matches!(same, Fetch::NotModified), "not modified");
    let heard = receiver
        .heard()
        .into_iter()
        .find(|heard| heard.path == "/same")
        .expect("heard");
    assert_eq!(heard.header("if-none-match"), Some("\"v1\""));
    assert_eq!(
        heard.header("if-modified-since"),
        Some("Tue, 01 Dec 2026 00:00:00 GMT")
    );
}

#[tokio::test]
async fn localhost_is_not_public() {
    let client = client(Addresses::PublicOnly);
    let url = first_target("https://localhost:9/", Addresses::PublicOnly).expect("a name");
    let refused = fetch(&client, url).await.expect_err("loopback");
    assert_eq!(
        refused,
        FetchError::Target(TargetRefusal::Refused(Refusal::NotPublic))
    );
}

#[tokio::test]
async fn cross_origin_redirect_strips_conditional_validators() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let target = Receiver::start(answer).await;
    let origin = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let origin_port = origin.local_addr().expect("addr").port();
    let target_url = format!("http://127.0.0.1:{}/page", target.port);
    tokio::spawn(async move {
        if let Ok((mut stream, _)) = origin.accept().await {
            let mut buf = [0_u8; 2048];
            let _ = stream.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 302 Found\r\nlocation: {target_url}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.shutdown().await;
        }
    });
    let client = client(Addresses::Any);
    let url = Url::parse(&format!("http://127.0.0.1:{origin_port}/redirect")).expect("url");
    let Ok(Fetch::Fetched(_)) = client
        .fetch(
            url,
            "application/rss+xml",
            ("\"secret-etag\"", "Tue, 01 Dec 2026 00:00:00 GMT"),
        )
        .await
    else {
        panic!("expected redirect fetch to succeed");
    };
    let heard = target.heard();
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].header("if-none-match"), None);
    assert_eq!(heard[0].header("if-modified-since"), None);
}

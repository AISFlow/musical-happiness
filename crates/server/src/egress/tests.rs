use std::sync::atomic::{AtomicUsize, Ordering};

use super::receiver::{Answer, Receiver};
use super::*;

fn public(text: &str) -> bool {
    is_public(text.parse().expect("an address"))
}

fn ip(text: &str) -> IpAddr {
    text.parse().expect("an address")
}

#[test]
fn only_addresses_of_hosts_on_the_internet_are_public() {
    for yes in [
        "1.1.1.1",
        "8.8.8.8",
        "93.184.216.34",
        "2606:4700:4700::1111",
        "2a00:1450:4001::200e",
        "::ffff:8.8.8.8",
    ] {
        assert!(public(yes), "{yes}");
    }
    for no in [
        "0.0.0.0",
        "0.1.2.3",
        "127.0.0.1",
        "127.255.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "192.0.0.8",
        "192.0.2.1",
        "192.88.99.1",
        "198.18.0.1",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "ff02::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "::127.0.0.1",
        "64:ff9b::a00:1",
        "2001::1",
        "2001:db8::1",
        "2002:a00:1::1",
        "3fff::1",
    ] {
        assert!(!public(no), "{no}");
    }
}

#[test]
fn an_address_written_in_the_url_is_read_in_its_plain_form() {
    for (url, address) in [
        ("https://127.0.0.1/x", Some("127.0.0.1")),
        ("https://0x7f.1/x", Some("127.0.0.1")),
        ("https://2130706433/x", Some("127.0.0.1")),
        ("https://[::1]/x", Some("::1")),
        ("https://[::ffff:127.0.0.1]/x", Some("::ffff:127.0.0.1")),
        ("https://169.254.169.254/latest", Some("169.254.169.254")),
        ("https://hooks.example.com/x", None),
    ] {
        let url = Url::parse(url).expect("a URL");
        assert_eq!(literal_address(&url), address.map(ip), "{url}");
    }
}

/// A name that resolves to an address that is not public, or to such an address among
/// public ones, is refused whole; with `Addresses::Any` it is not.
#[tokio::test]
async fn a_name_that_resolves_to_an_address_that_is_not_public_is_refused() {
    for answer in [
        vec!["169.254.169.254"],
        vec!["127.0.0.1"],
        vec!["::1"],
        vec!["10.0.0.1"],
        vec!["172.16.0.1"],
        vec!["192.168.1.1"],
        vec!["fe80::1"],
        vec!["169.254.1.1"],
        vec!["::ffff:127.0.0.1"],
        vec!["::ffff:169.254.169.254"],
        vec!["93.184.216.34", "10.0.0.1"],
        vec![],
    ] {
        let given: Vec<IpAddr> = answer.iter().map(|text| ip(text)).collect();
        let resolver = CheckedResolver::answering(Addresses::PublicOnly, move |_| given.clone());
        let refused = resolver
            .checked("hooks.example.test")
            .await
            .expect_err("refused");
        assert!(
            refused.downcast_ref::<RefusedAddress>().is_some(),
            "{answer:?}: {refused}"
        );
    }
    let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("10.0.0.1")]);
    assert!(resolver.checked("hooks.example.test").await.is_ok());
    let resolver = CheckedResolver::answering(Addresses::PublicOnly, |_| {
        vec![ip("93.184.216.34"), ip("2606:4700:4700::1111")]
    });
    assert!(resolver.checked("hooks.example.test").await.is_ok());
}

/// The system's resolver is checked as the given answers are.
#[tokio::test]
async fn localhost_from_the_system_resolver_is_refused() {
    let refused = CheckedResolver::new(Addresses::PublicOnly)
        .checked("localhost")
        .await
        .expect_err("refused");
    assert!(
        refused.downcast_ref::<RefusedAddress>().is_some(),
        "{refused}"
    );
}

/// A receiver on a loopback port: `/moved` answers 307 to `/elsewhere`, anything else
/// 200.
async fn receiver() -> Receiver {
    Receiver::start(|path| {
        if path == "/moved" {
            Answer::Redirect(307, "/elsewhere")
        } else {
            Answer::Status(200)
        }
    })
    .await
}

/// The client connects to the addresses the resolver checked: a name the system does
/// not know reaches the receiver it was answered with.
#[tokio::test]
async fn the_client_connects_to_the_address_that_was_checked() {
    let receiver = receiver().await;
    let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("127.0.0.1")]);
    let client = guarded_client_with(resolver).build().expect("a client");
    let response = client
        .post(format!("http://hooks.example.test:{}/", receiver.port))
        .send()
        .await
        .expect("reached");
    assert!(response.status().is_success());
    assert_eq!(receiver.count("/"), 1);
}

/// A name that resolved to a public address when it was checked, and to a loopback one
/// when the request connects, is refused then: every connection is checked as it is
/// resolved, and the receiver hears nothing.
#[tokio::test]
async fn an_answer_that_changes_between_the_check_and_the_connection_is_refused() {
    let receiver = receiver().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let resolver = CheckedResolver::answering(Addresses::PublicOnly, {
        let calls = Arc::clone(&calls);
        move |_| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                vec![ip("93.184.216.34")]
            } else {
                vec![ip("127.0.0.1")]
            }
        }
    });
    assert!(resolver.checked("rebinding.example.test").await.is_ok());
    let client = guarded_client_with(resolver).build().expect("a client");
    let error = client
        .post(format!("http://rebinding.example.test:{}/", receiver.port))
        .send()
        .await
        .expect_err("refused");
    assert!(is_refused_address(&error), "{error}");
    assert!(receiver.heard().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// A redirect is answered, not followed: what it points at is never asked.
#[tokio::test]
async fn a_redirect_is_not_followed() {
    let receiver = receiver().await;
    let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("127.0.0.1")]);
    let client = guarded_client_with(resolver).build().expect("a client");
    let response = client
        .post(format!("http://hooks.example.test:{}/moved", receiver.port))
        .send()
        .await
        .expect("answered");
    assert_eq!(response.status().as_u16(), 307);
    assert_eq!(receiver.count("/moved"), 1);
    assert_eq!(receiver.count("/elsewhere"), 0);
}

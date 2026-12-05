use std::net::IpAddr;

use super::*;
use crate::egress::receiver::{Answer, Receiver};

/// The vector a receiver checks its code against: computed apart from this code
/// (Python's `hmac`, SHA-256) over `t`, a dot, and the body.
#[test]
fn the_signature_is_the_hmac_of_the_time_a_dot_and_the_body() {
    let body = br#"{"id":"evt","type":"webhook.test"}"#;
    assert_eq!(
        signature(
            "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw",
            1_767_225_600,
            body
        ),
        "t=1767225600,v1=ff82aad935da14fb4f6d69979fa475a559add26ea8e2ff5fb7219919fc6edc0f"
    );
}

#[test]
fn a_secret_is_new_each_time_and_sealed_for_one_endpoint() {
    let secret = new_signing_secret();
    assert!(secret.starts_with("whsec_"), "{secret}");
    assert_eq!(secret.len(), "whsec_".len() + 43);
    assert_ne!(secret, new_signing_secret());
    assert_ne!(secret_context("o", "ab"), secret_context("oa", "b"));
}

fn client(addresses: Addresses, answer: &'static str) -> WebhookClient {
    let address: IpAddr = answer.parse().expect("an address");
    WebhookClient::with_resolver(
        CheckedResolver::answering(addresses, move |_| vec![address]),
        addresses,
        Duration::from_secs(2),
    )
    .expect("a client")
}

#[tokio::test]
async fn an_address_that_is_not_one_to_post_to_is_refused_when_it_is_registered() {
    let public_only = client(Addresses::PublicOnly, "93.184.216.34");
    for (url, refusal) in [
        ("not a url", UrlRefusal::NotAUrl),
        ("http://hooks.example.com/x", UrlRefusal::NotHttps),
        ("ftp://hooks.example.com/x", UrlRefusal::NotHttps),
        (
            "https://user:pw@hooks.example.com/x",
            UrlRefusal::Credentials,
        ),
        ("https://127.0.0.1/x", UrlRefusal::NotPublic),
        ("https://[::1]/x", UrlRefusal::NotPublic),
        ("https://[::ffff:127.0.0.1]/x", UrlRefusal::NotPublic),
        (
            "https://169.254.169.254/latest/meta-data",
            UrlRefusal::NotPublic,
        ),
        ("https://10.1.2.3/x", UrlRefusal::NotPublic),
        ("https://192.168.0.10/x", UrlRefusal::NotPublic),
        ("https://[fe80::1]/x", UrlRefusal::NotPublic),
    ] {
        assert_eq!(
            public_only.check_registered(url).await,
            Err(refusal),
            "{url}"
        );
    }
    assert_eq!(
        public_only
            .check_registered("https://hooks.example.com/x?token=1")
            .await,
        Ok(())
    );
    for answer in [
        "169.254.169.254",
        "127.0.0.1",
        "::1",
        "10.0.0.1",
        "::ffff:10.0.0.1",
    ] {
        assert_eq!(
            client(Addresses::PublicOnly, answer)
                .check_registered("https://hooks.example.com/x")
                .await,
            Err(UrlRefusal::NotPublic),
            "a name resolving to {answer}"
        );
    }
    let any = client(Addresses::Any, "127.0.0.1");
    assert_eq!(any.check_registered("http://127.0.0.1:9/x").await, Ok(()));
}

#[tokio::test]
async fn a_post_is_signed_and_names_its_event() {
    let receiver = Receiver::start(|_| Answer::Status(204)).await;
    let posted = client(Addresses::Any, "127.0.0.1")
        .post(
            &format!("http://hooks.example.test:{}/hook", receiver.port),
            "event-1",
            "whsec_s",
            b"{\"a\":1}".to_vec(),
            1_767_225_600,
        )
        .await;
    assert_eq!(posted.status, Some(204));
    assert_eq!(posted.error, None);
    let heard = receiver.heard();
    let heard = &heard[0];
    assert_eq!(heard.body, b"{\"a\":1}");
    assert_eq!(heard.header("fvoci-event-id"), Some("event-1"));
    assert_eq!(heard.header("content-type"), Some("application/json"));
    assert_eq!(
        heard.header("fvoci-signature"),
        Some(signature("whsec_s", 1_767_225_600, b"{\"a\":1}").as_str())
    );
}

#[tokio::test]
async fn a_post_that_is_not_taken_says_why() {
    let any = client(Addresses::Any, "127.0.0.1");
    let failing = Receiver::start(|_| Answer::Status(500)).await;
    let url = format!("http://hooks.example.test:{}/hook", failing.port);
    let posted = any.post(&url, "e", "s", Vec::new(), 0).await;
    assert_eq!(
        (posted.status, posted.error),
        (Some(500), Some(WebhookDeliveryError::Status))
    );

    let moved = Receiver::start(|path| {
        if path == "/hook" {
            Answer::Redirect(308, "/elsewhere")
        } else {
            Answer::Status(204)
        }
    })
    .await;
    let url = format!("http://hooks.example.test:{}/hook", moved.port);
    let posted = any.post(&url, "e", "s", Vec::new(), 0).await;
    assert_eq!(
        (posted.status, posted.error),
        (Some(308), Some(WebhookDeliveryError::Redirect))
    );
    assert_eq!(moved.count("/elsewhere"), 0, "not followed");

    // A receiver that answers after the time a post may take.
    let late = Receiver::start(|_| Answer::Late).await;
    let hasty = WebhookClient::with_resolver(
        CheckedResolver::answering(Addresses::Any, |_| vec![IpAddr::from([127, 0, 0, 1])]),
        Addresses::Any,
        Duration::from_millis(300),
    )
    .expect("a client");
    let url = format!("http://hooks.example.test:{}/hook", late.port);
    let posted = hasty.post(&url, "e", "s", Vec::new(), 0).await;
    assert_eq!(posted.error, Some(WebhookDeliveryError::Timeout));

    // A name that resolves to loopback where only public addresses are allowed.
    let posted = client(Addresses::PublicOnly, "127.0.0.1")
        .post("https://hooks.example.test/hook", "e", "s", Vec::new(), 0)
        .await;
    assert_eq!(posted.error, Some(WebhookDeliveryError::RefusedAddress));
    let posted = client(Addresses::PublicOnly, "93.184.216.34")
        .post("https://169.254.169.254/latest", "e", "s", Vec::new(), 0)
        .await;
    assert_eq!(posted.error, Some(WebhookDeliveryError::RefusedAddress));
}

//! A stand-in for Amazon SNS: the certificate of a key of its own at the path of a
//! signing certificate, the messages it signs with that key (`SignatureVersion` 2), and
//! the confirmations of subscriptions it is asked for. Two other paths of certificates
//! answer as SNS may: one it does not have (404), one it cannot give now (503). The server under test fetches
//! from it in place of the SNS host the URLs name (`sns_test_origin`). And the signature
//! a relay of the other providers' events puts on them ([`relay_signature`]).
#![allow(
    dead_code,
    reason = "the parity tests of organizations use a part of it, the API tests all"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use aws_lc_rs::encoding::{AsDer as _, Pkcs8V1Der};
use aws_lc_rs::hmac;
use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::KeySize;
use aws_lc_rs::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use axum::Router;
use axum::extract::RawQuery;
use axum::http::StatusCode;
use axum::routing::get;
use base64::Engine as _;
use fvoci_server::config::mail_events::MailEventSettings;
use serde_json::{Value, json};

/// The topic the server takes notifications of.
pub(crate) const TOPIC: &str = "arn:aws:sns:us-east-1:123456789012:fvoci-ses";

/// The path of the certificate, at SNS's host in the topic's region.
const CERTIFICATE_PATH: &str = "/SimpleNotificationService-0123456789abcdef0123456789abcdef.pem";

/// The path of a certificate SNS does not have: answered 404.
pub(crate) const MISSING_CERTIFICATE_PATH: &str = "/SimpleNotificationService-missing.pem";

/// The path of a certificate SNS cannot give now: answered 503.
pub(crate) const UNAVAILABLE_CERTIFICATE_PATH: &str = "/SimpleNotificationService-unavailable.pem";

/// What the fake was asked for.
#[derive(Clone, Default)]
struct Seen {
    certificates: Arc<AtomicUsize>,
    missing: Arc<AtomicUsize>,
    unavailable: Arc<AtomicUsize>,
    confirmations: Arc<Mutex<Vec<String>>>,
}

pub(crate) struct FakeSns {
    key: RsaKeyPair,
    origin: String,
    seen: Seen,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for FakeSns {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl FakeSns {
    pub(crate) async fn start() -> Self {
        let key = RsaKeyPair::generate(KeySize::Rsa2048).expect("a key");
        let pkcs8: Pkcs8V1Der<'static> = key.as_der().expect("its PKCS #8");
        let signing = rcgen::KeyPair::try_from(pkcs8.as_ref()).expect("rcgen reads the key");
        let pem = rcgen::CertificateParams::new(vec!["sns.amazonaws.com".to_owned()])
            .expect("params")
            .self_signed(&signing)
            .expect("a certificate")
            .pem();
        let seen = Seen::default();
        let certificate = {
            let seen = seen.clone();
            move || {
                seen.certificates.fetch_add(1, Ordering::SeqCst);
                let pem = pem.clone();
                async move { pem }
            }
        };
        let confirm = {
            let seen = seen.clone();
            move |RawQuery(query): RawQuery| {
                seen.confirmations
                    .lock()
                    .expect("confirmations")
                    .push(query.unwrap_or_default());
                async { "<ConfirmSubscriptionResponse/>" }
            }
        };
        let missing = {
            let seen = seen.clone();
            move || {
                seen.missing.fetch_add(1, Ordering::SeqCst);
                async { StatusCode::NOT_FOUND }
            }
        };
        let unavailable = {
            let seen = seen.clone();
            move || {
                seen.unavailable.fetch_add(1, Ordering::SeqCst);
                async { StatusCode::SERVICE_UNAVAILABLE }
            }
        };
        let app = Router::new()
            .route(CERTIFICATE_PATH, get(certificate))
            .route(MISSING_CERTIFICATE_PATH, get(missing))
            .route(UNAVAILABLE_CERTIFICATE_PATH, get(unavailable))
            .route("/", get(confirm));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let origin = format!("http://{}", listener.local_addr().expect("its address"));
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.expect("the fake serves");
        });
        Self {
            key,
            origin,
            seen,
            task,
        }
    }

    /// The server's keys: this topic, fetched from this fake.
    pub(crate) fn settings(&self) -> MailEventSettings {
        MailEventSettings {
            mail_events_sns_topic_arns: vec![TOPIC.to_owned()],
            sns_test_origin: Some(self.origin.clone()),
            ..MailEventSettings::default()
        }
    }

    /// How often the certificate was fetched.
    pub(crate) fn certificate_fetches(&self) -> usize {
        self.seen.certificates.load(Ordering::SeqCst)
    }

    /// How often the certificate SNS does not have, and the one it cannot give now,
    /// were asked for.
    pub(crate) fn unfetchable_fetches(&self) -> (usize, usize) {
        (
            self.seen.missing.load(Ordering::SeqCst),
            self.seen.unavailable.load(Ordering::SeqCst),
        )
    }

    /// The queries of the confirmations asked for.
    pub(crate) fn confirmations(&self) -> Vec<String> {
        self.seen
            .confirmations
            .lock()
            .expect("confirmations")
            .clone()
    }

    /// Signs `envelope` as SNS does: its signed members, by their names, then the
    /// signature over them and the URL of the certificate.
    pub(crate) fn sign(&self, mut envelope: Value) -> Value {
        envelope["SignatureVersion"] = json!("2");
        envelope["SigningCertURL"] = json!(format!(
            "https://sns.us-east-1.amazonaws.com{CERTIFICATE_PATH}"
        ));
        let names: &[&str] = if envelope["Type"] == "Notification" {
            &[
                "Message",
                "MessageId",
                "Subject",
                "Timestamp",
                "TopicArn",
                "Type",
            ]
        } else {
            &[
                "Message",
                "MessageId",
                "SubscribeURL",
                "Timestamp",
                "Token",
                "TopicArn",
                "Type",
            ]
        };
        let mut text = String::new();
        for name in names {
            if let Some(value) = envelope.get(*name).and_then(Value::as_str) {
                for piece in [*name, "\n", value, "\n"] {
                    text.push_str(piece);
                }
            }
        }
        let mut signature = vec![0; self.key.public_modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                text.as_bytes(),
                &mut signature,
            )
            .expect("signed");
        envelope["Signature"] = json!(base64::engine::general_purpose::STANDARD.encode(signature));
        envelope
    }

    /// A signed notification of SES's `message`, sent now.
    pub(crate) fn notification(&self, id: &str, message: &Value) -> Value {
        self.sign(json!({
            "Type": "Notification",
            "MessageId": id,
            "TopicArn": TOPIC,
            "Message": message.to_string(),
            "Timestamp": jiff::Timestamp::now().to_string(),
            "UnsubscribeURL": "https://sns.us-east-1.amazonaws.com/?Action=Unsubscribe",
        }))
    }
}

/// What SES says of a bounce of `bounce_type` of `recipient`, with `feedback_id`.
pub(crate) fn bounce(bounce_type: &str, recipient: &str, feedback_id: &str) -> Value {
    json!({
        "notificationType": "Bounce",
        "bounce": {
            "bounceType": bounce_type,
            "bounceSubType": "General",
            "bouncedRecipients": [{"emailAddress": recipient}],
            "timestamp": jiff::Timestamp::now().to_string(),
            "feedbackId": feedback_id,
        },
        "mail": {"messageId": "message"},
    })
}

/// What SES says of a complaint of `recipient`.
pub(crate) fn complaint(recipient: &str, feedback_id: &str) -> Value {
    json!({
        "notificationType": "Complaint",
        "complaint": {
            "complainedRecipients": [{"emailAddress": recipient}],
            "feedbackId": feedback_id,
            "complaintFeedbackType": "abuse",
        },
    })
}

/// The value of `Fvoci-Mail-Event-Signature` of `body` signed at `at` (Unix seconds)
/// with `secret`.
pub(crate) fn relay_signature(secret: &str, at: i64, body: &str) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let tag = hmac::sign(&key, format!("{at}.{body}").as_bytes());
    format!("sha256={}", fvoci_model::lower_hex(tag.as_ref()))
}

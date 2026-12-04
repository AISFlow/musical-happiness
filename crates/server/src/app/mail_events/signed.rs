//! The events a relay signs for a provider whose own events cannot be verified here
//! (OCI Email Delivery, Cloudflare Email Service), or for any other way of sending.
//!
//! The relay sends `POST /api/v1/mail-events/signed` with a JSON body ([`SignedEvent`])
//! and two headers: `Fvoci-Mail-Event-Timestamp`, the Unix time in seconds, and
//! `Fvoci-Mail-Event-Signature`, `sha256=` and the HMAC-SHA256, in lower-case hexadecimal, of
//! the timestamp, a `.` and the body under `mail_events_secret`. A timestamp more than
//! [`MAX_SKEW_SECONDS`] from the server's clock is refused; the same `id` of a provider
//! is taken once.

use aws_lc_rs::hmac;
use fvoci_model::MailEventSource;
use fvoci_store::MailEventKind;
use serde::Deserialize;

use super::ses::{MAX_RECIPIENTS, address_of};

/// How far the timestamp may be from the server's clock, either way.
pub(super) const MAX_SKEW_SECONDS: i64 = 5 * 60;

/// The most characters of an event's identifier.
const MAX_ID_CHARS: usize = 200;

/// An event a relay signs.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SignedEvent {
    /// The provider's identifier of the event, the same however often it is sent:
    /// 1 to 200 characters, none of them a control character.
    pub(super) id: String,
    /// `oci`, `cloudflare` or `relay` (any other way).
    pub(super) provider: String,
    /// `hard_bounce`, `soft_bounce` or `complaint`.
    #[serde(rename = "type")]
    pub(super) kind: String,
    /// The recipients the event is about: 1 to 100 addresses.
    pub(super) recipients: Vec<String>,
}

/// A signed event, read.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Event {
    pub(super) source: MailEventSource,
    pub(super) id: String,
    pub(super) kind: MailEventKind,
    pub(super) recipients: Vec<String>,
}

/// The secret of the relay's signatures.
pub(super) struct Secret(hmac::Key);

impl Secret {
    pub(super) fn new(secret: &str) -> Self {
        Self(hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes()))
    }

    /// Whether `signature` (the header's value) signs `timestamp` and `body`, and the
    /// timestamp is within [`MAX_SKEW_SECONDS`] of `now` (Unix seconds). The tag is
    /// compared in constant time.
    pub(super) fn verifies(&self, timestamp: &str, signature: &str, body: &[u8], now: i64) -> bool {
        let Some(tag) = signature.strip_prefix("sha256=").and_then(hex_tag) else {
            return false;
        };
        let fresh = timestamp.len() <= 12
            && timestamp.bytes().all(|b| b.is_ascii_digit())
            && timestamp
                .parse::<i64>()
                .is_ok_and(|at| (at - now).abs() <= MAX_SKEW_SECONDS);
        let mut signed = Vec::with_capacity(timestamp.len() + 1 + body.len());
        signed.extend_from_slice(timestamp.as_bytes());
        signed.push(b'.');
        signed.extend_from_slice(body);
        let matches = hmac::verify(&self.0, &signed, &tag).is_ok();
        fresh && matches
    }
}

/// Thirty-two bytes from 64 lower-case hexadecimal digits.
fn hex_tag(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut tag = [0_u8; 32];
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, [high, low]) in tag.iter_mut().zip(pairs) {
        *byte = (value(*high)? << 4) | value(*low)?;
    }
    Some(tag)
}

/// Reads the body of a signed event: `None` if it is no such event.
pub(super) fn read(body: &[u8]) -> Option<Event> {
    let event: SignedEvent = serde_json::from_slice(body).ok()?;
    let source = match event.provider.as_str() {
        "oci" => MailEventSource::Oci,
        "cloudflare" => MailEventSource::Cloudflare,
        "relay" => MailEventSource::Relay,
        _ => return None,
    };
    let kind = match event.kind.as_str() {
        "hard_bounce" => MailEventKind::HardBounce,
        "soft_bounce" => MailEventKind::SoftBounce,
        "complaint" => MailEventKind::Complaint,
        _ => return None,
    };
    let id_ok = (1..=MAX_ID_CHARS).contains(&event.id.chars().count())
        && !event.id.chars().any(char::is_control);
    let recipients: Vec<String> = event
        .recipients
        .iter()
        .map(|recipient| address_of(recipient).to_owned())
        .collect();
    let recipients_ok = (1..=MAX_RECIPIENTS).contains(&recipients.len())
        && recipients.iter().all(|address| address.contains('@'));
    (id_ok && recipients_ok).then_some(Event {
        source,
        id: event.id,
        kind,
        recipients,
    })
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;

    const NOW: i64 = 1_796_428_800;

    fn sign(secret: &str, timestamp: &str, body: &[u8]) -> String {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
        let mut signed = timestamp.as_bytes().to_vec();
        signed.push(b'.');
        signed.extend_from_slice(body);
        let tag = hmac::sign(&key, &signed);
        tag.as_ref()
            .iter()
            .fold(String::from("sha256="), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            })
    }

    #[test]
    fn a_signature_verifies_its_timestamp_and_body_within_five_minutes() {
        let secret = Secret::new("the-relay-secret-of-thirty-two-chars");
        let body = br#"{"id":"e1"}"#;
        let at = NOW.to_string();
        let good = sign("the-relay-secret-of-thirty-two-chars", &at, body);
        assert!(secret.verifies(&at, &good, body, NOW));
        assert!(secret.verifies(&at, &good, body, NOW + MAX_SKEW_SECONDS));
        assert!(
            !secret.verifies(&at, &good, body, NOW + MAX_SKEW_SECONDS + 1),
            "stale"
        );
        assert!(
            !secret.verifies(&at, &good, body, NOW - MAX_SKEW_SECONDS - 1),
            "ahead"
        );
        assert!(
            !secret.verifies(&at, &good, br#"{"id":"e2"}"#, NOW),
            "another body"
        );
        let later = (NOW + 1).to_string();
        assert!(
            !secret.verifies(&later, &good, body, NOW),
            "another timestamp"
        );
        let other = sign("another-secret-of-thirty-two-chars!!", &at, body);
        assert!(!secret.verifies(&at, &other, body, NOW), "another secret");
        assert!(
            !secret.verifies(&at, &good.to_uppercase(), body, NOW),
            "upper case"
        );
        assert!(!secret.verifies(&at, &good[7..], body, NOW), "no prefix");
        assert!(!secret.verifies("+1796428800", &good, body, NOW), "a sign");
        assert!(!secret.verifies(&at, "sha256=", body, NOW), "no tag");
    }

    #[test]
    fn an_event_names_its_provider_kind_id_and_recipients() {
        let body = br#"{"id":"oci-1","provider":"oci","type":"hard_bounce",
            "recipients":["A@Example.test","<b@example.test>"]}"#;
        assert_eq!(
            read(body),
            Some(Event {
                source: MailEventSource::Oci,
                id: "oci-1".to_owned(),
                kind: MailEventKind::HardBounce,
                recipients: vec!["A@Example.test".to_owned(), "b@example.test".to_owned()],
            })
        );
        for bad in [
            r#"{"id":"1","provider":"ses","type":"hard_bounce","recipients":["a@b"]}"#,
            r#"{"id":"1","provider":"operator","type":"hard_bounce","recipients":["a@b"]}"#,
            r#"{"id":"1","provider":"oci","type":"delivery","recipients":["a@b"]}"#,
            r#"{"id":"","provider":"oci","type":"complaint","recipients":["a@b"]}"#,
            r#"{"id":"a\nb","provider":"oci","type":"complaint","recipients":["a@b"]}"#,
            r#"{"id":"1","provider":"oci","type":"complaint","recipients":[]}"#,
            r#"{"id":"1","provider":"oci","type":"complaint","recipients":["nobody"]}"#,
            r#"{"id":"1","provider":"oci","type":"complaint","recipients":["a@b"],"x":1}"#,
            "not json",
        ] {
            assert_eq!(read(bad.as_bytes()), None, "{bad}");
        }
        let long = format!(
            r#"{{"id":"{}","provider":"relay","type":"soft_bounce","recipients":["a@b"]}}"#,
            "x".repeat(MAX_ID_CHARS + 1)
        );
        assert_eq!(read(long.as_bytes()), None);
    }
}

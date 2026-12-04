//! The suppression list as the queue reads it: before a message is handed to the way of
//! sending, its recipient is looked up, and a message to an address on the list is not
//! sent and not tried again. No kind of mail passes the list: a recipient who bounced
//! for good, complained, or was put there by the operator gets nothing until the
//! operator lifts it.
//!
//! An address is looked up by its keyed digest ([`AddressDigests`]), the one form the
//! list keeps.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use aws_lc_rs::hmac;
use fvoci_model::MailSuppressionReason;
use fvoci_store::Store;

use crate::auth::sealed::SecretKey;
use crate::metrics::SuppressedFor;

/// What the key of the digests is derived for: changing it, or the server's key,
/// leaves every digest on the list matching no address.
const PURPOSE: &str = "mail-suppression-address/v1";

/// Makes the digest an address is kept under: HMAC-SHA256, under a key derived from the
/// server's `FVOCI_SECRET_KEY`, of the address trimmed and in lower case, as 64
/// lower-case hexadecimal digits.
#[derive(Clone)]
pub(crate) struct AddressDigests {
    key: hmac::Key,
}

impl fmt::Debug for AddressDigests {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AddressDigests(..)")
    }
}

impl AddressDigests {
    /// The digests of the server's `secret`.
    pub(crate) fn new(secret: &SecretKey) -> Self {
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, &secret.derive(PURPOSE)),
        }
    }

    /// The digest of `address`, in whatever case and with whatever spaces around it.
    pub(crate) fn of(&self, address: &str) -> String {
        let normalized = address.trim().to_lowercase();
        let tag = hmac::sign(&self.key, normalized.as_bytes());
        let mut hex = String::with_capacity(64);
        for byte in tag.as_ref() {
            hex.push(char::from(HEX[usize::from(byte >> 4)]));
            hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        hex
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// The future a lookup of the list returns.
pub(super) type Lookup<'a> =
    Pin<Box<dyn Future<Output = Option<MailSuppressionReason>> + Send + 'a>>;

/// Where the queue asks whether an address may be mailed.
pub(super) trait SuppressionList: Send + Sync + 'static {
    /// Why `address` is on the list, or `None` if it may be mailed. A list that cannot
    /// be read says `None`: one message more to an address that bounced harms less than
    /// holding every message back while the database is away.
    fn reason_of<'a>(&'a self, address: &'a str) -> Lookup<'a>;
}

/// The list the store keeps.
pub(super) struct StoredList {
    digests: AddressDigests,
    store: Store,
}

impl StoredList {
    pub(super) fn new(digests: AddressDigests, store: Store) -> Self {
        Self { digests, store }
    }
}

impl SuppressionList for StoredList {
    fn reason_of<'a>(&'a self, address: &'a str) -> Lookup<'a> {
        Box::pin(async move {
            match self.store.mail_suppressed(&self.digests.of(address)).await {
                Ok(found) => found.map(|suppressed| suppressed.reason),
                Err(error) => {
                    tracing::warn!(
                        %error,
                        "the suppression list could not be read: the message is sent"
                    );
                    None
                }
            }
        })
    }
}

/// The label a message not sent for `reason` is counted under.
pub(super) const fn counted_as(reason: MailSuppressionReason) -> SuppressedFor {
    match reason {
        MailSuppressionReason::HardBounce => SuppressedFor::HardBounce,
        MailSuppressionReason::Complaint => SuppressedFor::Complaint,
        MailSuppressionReason::Manual => SuppressedFor::Manual,
        MailSuppressionReason::SoftBounceThreshold => SuppressedFor::SoftBounceThreshold,
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::*;

    #[test]
    fn each_reason_is_counted_under_its_own_spelling() {
        for reason in MailSuppressionReason::ALL {
            assert_eq!(counted_as(reason).as_str(), reason.as_str(), "{reason:?}");
        }
    }

    fn key(byte: u8) -> SecretKey {
        SecretKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([byte; 32]))
            .expect("a key")
    }

    #[test]
    fn an_address_has_one_digest_in_any_case_and_none_under_another_key() {
        let digests = AddressDigests::new(&key(1));
        let one = digests.of("Person@Example.TEST");
        assert_eq!(one.len(), 64);
        assert!(one.bytes().all(|b| HEX.contains(&b)), "{one}");
        assert_eq!(one, digests.of("  person@example.test "));
        assert_ne!(one, digests.of("other@example.test"));
        assert_ne!(one, AddressDigests::new(&key(2)).of("person@example.test"));
        assert!(!format!("{digests:?}").contains(&one));
    }
}

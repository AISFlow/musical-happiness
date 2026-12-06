//! How the request log shows a client's address: `log_client_address`.

use std::net::IpAddr;

use anyhow::bail;

use crate::auth::sealed::SecretKey;

/// The purpose the key of [`ClientLog::Hmac`] is derived from `secret_key` for.
const PURPOSE: &str = "log-client-address/v1";

/// How many bytes of the HMAC the log shows: 96 bits, which no two clients of a server
/// share by chance.
const SHOWN_BYTES: usize = 12;

/// How the request log shows a client's address. It changes the log alone: the limits
/// that count by address count by the address itself.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum ClientLog {
    /// The address as it is.
    #[default]
    Full,
    /// An HMAC-SHA256 of the address under a key derived from `secret_key`: the same
    /// client is the same value, and nobody without the key finds the address from it.
    /// Whoever has the key finds an IPv4 address by trying all of them.
    Hmac([u8; 32]),
    /// Nothing of the address.
    Off,
}

impl std::fmt::Debug for ClientLog {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Full => "Full",
            Self::Hmac(_) => "Hmac",
            Self::Off => "Off",
        })
    }
}

impl ClientLog {
    /// The way `value` names, with the key of `secret_key` for `hmac`.
    ///
    /// # Errors
    ///
    /// Fails for another value, and for `hmac` without `secret_key`.
    pub(super) fn parse(value: &str, secret_key: Option<&SecretKey>) -> anyhow::Result<Self> {
        Ok(match value {
            "full" => Self::Full,
            "off" => Self::Off,
            "hmac" => match secret_key {
                Some(key) => Self::Hmac(key.derive(PURPOSE)),
                None => bail!(
                    "log_client_address \"hmac\" needs FVOCI_SECRET_KEY: the addresses are \
                     keyed with it"
                ),
            },
            other => {
                bail!("log_client_address {other:?} is not one of \"full\", \"hmac\" and \"off\"")
            }
        })
    }

    /// What the log shows of `address`.
    #[must_use]
    pub fn shown(&self, address: IpAddr) -> String {
        match self {
            Self::Full => address.to_string(),
            Self::Hmac(key) => {
                let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, key);
                let tag = aws_lc_rs::hmac::sign(&key, address.to_string().as_bytes());
                let shown = tag.as_ref().get(..SHOWN_BYTES).unwrap_or_default();
                format!("hmac:{}", fvoci_model::lower_hex(shown))
            }
            Self::Off => "-".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const V4: &str = "192.0.2.7";
    const V6: &str = "2001:db8::7";

    fn key(byte: u8) -> SecretKey {
        use base64::Engine as _;
        let text = base64::engine::general_purpose::STANDARD.encode([byte; 32]);
        SecretKey::from_base64(&text).expect("a key")
    }

    #[test]
    fn full_shows_the_address_and_off_nothing_of_it() {
        for address in [V4, V6] {
            let ip: IpAddr = address.parse().expect("an address");
            assert_eq!(
                ClientLog::parse("full", None).expect("full").shown(ip),
                address
            );
            assert_eq!(ClientLog::parse("off", None).expect("off").shown(ip), "-");
        }
        assert_eq!(ClientLog::default(), ClientLog::Full);
    }

    #[test]
    fn hmac_shows_one_client_the_same_and_no_part_of_its_address() {
        let one = ClientLog::parse("hmac", Some(&key(b'A'))).expect("hmac");
        let other = ClientLog::parse("hmac", Some(&key(b'B'))).expect("hmac");
        let v4: IpAddr = V4.parse().expect("an address");
        let v6: IpAddr = V6.parse().expect("an address");
        let shown = one.shown(v4);
        assert_eq!(shown.len(), "hmac:".len() + 2 * SHOWN_BYTES, "{shown}");
        assert!(shown.starts_with("hmac:"), "{shown}");
        assert!(!shown.contains("192") && !shown.contains("2001"), "{shown}");
        assert_eq!(one.shown(v4), shown, "the same client is the same value");
        assert_ne!(one.shown(v6), shown);
        assert_ne!(other.shown(v4), shown, "another key, another value");
        assert_eq!(format!("{one:?}"), "Hmac", "the key is never written");
    }

    #[test]
    fn hmac_needs_the_secret_key_and_other_values_are_refused() {
        let refused = ClientLog::parse("hmac", None).expect_err("no key");
        assert!(
            refused.to_string().contains("FVOCI_SECRET_KEY"),
            "{refused}"
        );
        for value in ["", "Full", "hash", "none"] {
            assert!(ClientLog::parse(value, None).is_err(), "{value:?}");
        }
    }
}

//! Bearer key loading and constant-time comparison.

use std::fmt;
use std::fs;
use std::path::Path;

use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

/// Minimum accepted length for a configured bearer API key.
pub const MIN_KEY_BYTES: usize = 16;

/// Errors returned while loading the bearer API key from disk.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    /// Reading the key file failed.
    #[error("reading api key file: {0}")]
    Io(#[from] std::io::Error),
    /// Key was empty or shorter than [`MIN_KEY_BYTES`].
    #[error("api key must be at least {MIN_KEY_BYTES} bytes after trimming trailing newline")]
    TooShort,
    /// Key contained forbidden whitespace or control characters.
    #[error("api key must contain only visible ASCII characters")]
    InvalidCharacters,
}

/// Bearer key held only as its SHA-256 digest for constant-time verification.
///
/// Comparing fixed 32-byte SHA-256 digests with `subtle::ConstantTimeEq` avoids
/// leaking either the key bytes or the key length via timing side channels.
#[derive(Clone)]
pub struct BearerKey {
    digest: [u8; 32],
}

impl fmt::Debug for BearerKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BearerKey(<redacted>)")
    }
}

impl BearerKey {
    /// Parses and validates a raw bearer key string.
    ///
    /// Strips at most one trailing `\r\n` or `\n` (common for secret files mounted
    /// by Docker or Kubernetes) and validates visible ASCII characters and length.
    ///
    /// # Errors
    ///
    /// Returns [`KeyError`] if the key is too short or contains control/whitespace bytes.
    pub fn parse(raw: &str) -> Result<Self, KeyError> {
        let trimmed = raw
            .strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw);
        if trimmed.len() < MIN_KEY_BYTES {
            return Err(KeyError::TooShort);
        }
        if !trimmed.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(KeyError::InvalidCharacters);
        }
        Ok(Self {
            digest: hash_key(trimmed.as_bytes()),
        })
    }

    /// Reads and validates a bearer key from `path`.
    ///
    /// # Errors
    ///
    /// Returns [`KeyError`] if the file cannot be read or holds an invalid key.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, KeyError> {
        let content = fs::read_to_string(path)?;
        Self::parse(&content)
    }

    /// Checks an `Authorization` header value in constant time.
    ///
    /// Expects `Bearer <token>`: the scheme in any case (RFC 9110), then one or more
    /// spaces (RFC 6750 §2.1).
    pub fn matches_header(&self, authorization: Option<&str>) -> bool {
        let Some(header) = authorization else {
            return false;
        };
        let Some((scheme, token)) = header.split_once(' ') else {
            return false;
        };
        let token = token.trim_start_matches(' ');
        if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() {
            return false;
        }
        let candidate = hash_key(token.as_bytes());
        bool::from(self.digest.ct_eq(&candidate))
    }
}

fn hash_key(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

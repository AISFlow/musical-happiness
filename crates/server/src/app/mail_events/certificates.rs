//! What the server fetches from SNS: its signing certificates, whose keys are kept by
//! their URL (the name of a certificate changes with it), and the confirmation of a
//! subscription. Only URLs [`super::sns`] checked are fetched, over HTTPS, at public
//! addresses only, without proxies or redirects, and a certificate is read up to
//! [`MAX_CERTIFICATE_BYTES`].

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Url;
use tokio_rustls::rustls::pki_types::CertificateDer;
use tokio_rustls::rustls::pki_types::pem::PemObject as _;

use crate::auth::oidc::fetch::{Addresses, CONNECT_TIMEOUT, CheckedResolver};

/// The most bytes of a certificate's PEM.
const MAX_CERTIFICATE_BYTES: usize = 16 * 1024;

/// How many certificates' keys are kept.
const MAX_KEPT: usize = 16;

/// How long a fetch takes at most, connecting included.
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

/// A fetch from SNS that gave nothing to go on. Its cause is logged, never answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FetchFailed;

#[derive(Debug, Default)]
struct Kept {
    keys: HashMap<String, Arc<[u8]>>,
    order: VecDeque<String>,
}

/// The client of SNS and the keys of the certificates fetched with it.
#[derive(Debug)]
pub(super) struct Certificates {
    http: reqwest::Client,
    /// Where the fetches go instead of the host of their URL: a server of the tests.
    test_origin: Option<Url>,
    kept: Mutex<Kept>,
}

impl Certificates {
    /// A client of SNS; with `test_origin`, one of a loopback server of the tests.
    ///
    /// # Errors
    ///
    /// Returns an error if the TLS backend cannot be set up, or `test_origin` is no URL.
    pub(super) fn new(test_origin: Option<&str>) -> anyhow::Result<Self> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(FETCH_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT);
        let (http, test_origin) = match test_origin {
            None => (
                builder
                    .https_only(true)
                    .dns_resolver(Arc::new(CheckedResolver::new(Addresses::PublicOnly)))
                    .build()?,
                None,
            ),
            Some(origin) => (builder.build()?, Some(Url::parse(origin)?)),
        };
        Ok(Self {
            http,
            test_origin,
            kept: Mutex::new(Kept::default()),
        })
    }

    /// Where a checked `url` is fetched from.
    fn target(&self, url: &Url) -> Url {
        let Some(origin) = &self.test_origin else {
            return url.clone();
        };
        let mut target = origin.clone();
        target.set_path(url.path());
        target.set_query(url.query());
        target
    }

    /// The public key (`SubjectPublicKeyInfo`, DER) of the certificate at `url`.
    pub(super) async fn key(&self, url: &Url) -> Result<Arc<[u8]>, FetchFailed> {
        if let Some(key) = self.kept().keys.get(url.as_str()) {
            return Ok(Arc::clone(key));
        }
        let pem = self.read(url).await?;
        let key: Arc<[u8]> = CertificateDer::from_pem_slice(&pem)
            .ok()
            .and_then(|certificate| subject_public_key_info(&certificate).map(Arc::from))
            .ok_or_else(|| {
                tracing::warn!("the signing certificate of SNS is no X.509 certificate in PEM");
                FetchFailed
            })?;
        let mut kept = self.kept();
        if !kept.keys.contains_key(url.as_str()) {
            if kept.order.len() >= MAX_KEPT
                && let Some(oldest) = kept.order.pop_front()
            {
                kept.keys.remove(&oldest);
            }
            kept.order.push_back(url.as_str().to_owned());
            kept.keys.insert(url.as_str().to_owned(), Arc::clone(&key));
        }
        Ok(key)
    }

    /// Confirms a subscription at its checked `url`.
    pub(super) async fn confirm(&self, url: &Url) -> Result<(), FetchFailed> {
        self.read(url).await.map(drop)
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().expect("the keys of SNS")
    }

    /// The body of a `GET` of `url` that answered 2xx, up to [`MAX_CERTIFICATE_BYTES`].
    async fn read(&self, url: &Url) -> Result<Vec<u8>, FetchFailed> {
        let failed = |what: &str, cause: &dyn std::fmt::Display| {
            tracing::warn!(host = url.host_str(), %cause, "a fetch from SNS failed: {what}");
            FetchFailed
        };
        let mut response = self
            .http
            .get(self.target(url))
            .send()
            .await
            .map_err(|error| failed("no answer", &error))?;
        if !response.status().is_success() {
            return Err(failed("its status", &response.status()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| failed("its body", &error))?
        {
            if body.len() + chunk.len() > MAX_CERTIFICATE_BYTES {
                return Err(failed("too long", &MAX_CERTIFICATE_BYTES));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

/// The `SubjectPublicKeyInfo` of an X.509 certificate, whole (its own tag and length
/// included): the seventh element of the `TBSCertificate`, the first of the certificate
/// (RFC 5280, section 4.1). The key itself is read by the verification.
pub(super) fn subject_public_key_info(certificate: &[u8]) -> Option<Vec<u8>> {
    let (certificate, _) = element(certificate, SEQUENCE)?;
    let (mut tbs, _) = element(certificate.contents, SEQUENCE)?;
    // The version is optional and tagged [0]; the serial number, the algorithm of the
    // signature, the issuer, the validity and the subject come before the key.
    if tbs.contents.first() == Some(&0xa0) {
        tbs.contents = element(tbs.contents, 0xa0)?.1;
    }
    let mut rest = tbs.contents;
    for tag in [0x02, SEQUENCE, SEQUENCE, SEQUENCE, SEQUENCE] {
        rest = element(rest, tag)?.1;
    }
    let (key, _) = element(rest, SEQUENCE)?;
    Some(key.whole.to_vec())
}

const SEQUENCE: u8 = 0x30;

/// One DER element: the bytes of it whole and of its contents.
struct Element<'a> {
    whole: &'a [u8],
    contents: &'a [u8],
}

/// The element at the start of `bytes`, which must have `tag` and a definite length of
/// up to four bytes; and the bytes after it.
fn element(bytes: &[u8], tag: u8) -> Option<(Element<'_>, &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    let (&length_byte, mut rest) = rest.split_first()?;
    if first != tag {
        return None;
    }
    let length = if length_byte < 0x80 {
        usize::from(length_byte)
    } else {
        let count = usize::from(length_byte & 0x7f);
        if count == 0 || count > 4 || rest.len() < count {
            return None;
        }
        let (digits, after) = rest.split_at(count);
        rest = after;
        digits
            .iter()
            .fold(0_usize, |length, digit| (length << 8) | usize::from(*digit))
    };
    if rest.len() < length {
        return None;
    }
    let header = bytes.len() - rest.len();
    let (contents, after) = rest.split_at(length);
    Some((
        Element {
            whole: &bytes[..header + length],
            contents,
        },
        after,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_of_a_certificate_is_its_subject_public_key_info() {
        let key = rcgen::KeyPair::generate().expect("a key");
        let certificate = rcgen::CertificateParams::new(vec!["sns.amazonaws.com".to_owned()])
            .expect("params")
            .self_signed(&key)
            .expect("a certificate");
        let read = subject_public_key_info(certificate.der()).expect("its key");
        assert_eq!(read, rcgen::PublicKeyData::subject_public_key_info(&key));
        assert!(subject_public_key_info(b"").is_none());
        assert!(subject_public_key_info(&certificate.der()[..40]).is_none());
        assert!(subject_public_key_info(&[0x30, 0x84, 0xff, 0xff, 0xff, 0xff]).is_none());
    }
}

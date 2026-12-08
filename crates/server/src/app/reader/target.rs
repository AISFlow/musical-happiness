//! Where the reader may fetch from: one check ([`checked`]) of the address a person
//! gave and of every address a redirect names, before anything is sent to it.

use fvoci_model::reader::URL_MAX_CHARS;
use reqwest::Url;

use crate::egress::{Addresses, Refusal, check_target};

/// Why an address is not fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetRefusal {
    /// It is no address.
    NotUrl,
    /// It is longer than [`URL_MAX_CHARS`], as written once read.
    TooLong,
    /// The guard of the requests to addresses people named refuses it.
    Refused(Refusal),
}

impl TargetRefusal {
    /// The code of the refusal, as a feed keeps the reason its last refresh failed.
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NotUrl => "not_url",
            Self::TooLong => "too_long",
            Self::Refused(Refusal::NoHost) => "no_host",
            Self::Refused(Refusal::NotHttps) => "not_https",
            Self::Refused(Refusal::Credentials) => "credentials",
            Self::Refused(Refusal::NotPublic) => "not_public",
        }
    }
}

/// The address a person gave, as the reader fetches and keeps it: read as a URL, `http`
/// read as `https` where only public addresses are reached (the guard takes no plain
/// `http` there), without its fragment, and [`checked`].
///
/// # Errors
///
/// Returns why it is not fetched.
pub(crate) fn first_target(raw: &str, addresses: Addresses) -> Result<Url, TargetRefusal> {
    let mut url = Url::parse(raw.trim()).map_err(|_| TargetRefusal::NotUrl)?;
    if url.scheme() == "http" && addresses == Addresses::PublicOnly {
        url.set_scheme("https")
            .map_err(|()| TargetRefusal::NotUrl)?;
    }
    checked(url, addresses)
}

/// The address a redirect from `current` names in its `Location`, read against
/// `current`, and [`checked`]: a redirect is held to what the first address is.
///
/// # Errors
///
/// Returns why it is not fetched.
pub(crate) fn next_target(
    current: &Url,
    location: &str,
    addresses: Addresses,
) -> Result<Url, TargetRefusal> {
    let url = current
        .join(location.trim())
        .map_err(|_| TargetRefusal::NotUrl)?;
    checked(url, addresses)
}

/// The one check of every address fetched: [`check_target`] (a host, `https`, no
/// credentials, no address that is not public written as the host), and at most
/// [`URL_MAX_CHARS`] long as the URL is written, without its fragment.
fn checked(mut url: Url, addresses: Addresses) -> Result<Url, TargetRefusal> {
    url.set_fragment(None);
    check_target(&url, addresses).map_err(TargetRefusal::Refused)?;
    if url.as_str().len() > URL_MAX_CHARS {
        return Err(TargetRefusal::TooLong);
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::{TargetRefusal, first_target, next_target};
    use crate::egress::{Addresses, Refusal};

    const NOT_PUBLIC: Result<(), TargetRefusal> = Err(TargetRefusal::Refused(Refusal::NotPublic));

    fn first(raw: &str) -> Result<(), TargetRefusal> {
        first_target(raw, Addresses::PublicOnly).map(|_| ())
    }

    #[test]
    fn an_address_that_is_not_public_is_refused_however_it_is_written() {
        for raw in [
            "https://10.0.0.1/",
            "https://127.0.0.1/",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::1]/",
            "https://[fe80::1]/",
            "https://[::ffff:127.0.0.1]/",
            "https://2130706433/",
            "https://0x7f.1/",
            "https://0177.0.0.1/",
            "https://192.168.0.1:8443/",
            "https://100.64.0.1/",
            "http://127.0.0.1/",
        ] {
            assert_eq!(first(raw), NOT_PUBLIC, "{raw}");
        }
    }

    #[test]
    fn credentials_other_schemes_and_long_addresses_are_refused() {
        let refused = |reason| Err(TargetRefusal::Refused(reason));
        assert_eq!(
            first("https://user:pass@example.com/"),
            refused(Refusal::Credentials)
        );
        assert_eq!(first("ftp://example.com/"), refused(Refusal::NotHttps));
        assert_eq!(first("javascript:alert(1)"), refused(Refusal::NoHost));
        assert_eq!(first("file:///etc/passwd"), refused(Refusal::NoHost));
        assert_eq!(first("not a url"), Err(TargetRefusal::NotUrl));
        let long = format!("https://example.com/{}", "a".repeat(2048));
        assert_eq!(first(&long), Err(TargetRefusal::TooLong));
        // Each letter is three when written: the length is of the URL as written.
        let long = format!("https://example.com/{}", "가".repeat(700));
        assert_eq!(first(&long), Err(TargetRefusal::TooLong));
    }

    #[test]
    fn http_is_read_as_https_and_the_fragment_goes() {
        let url = first_target("http://example.com/a#b", Addresses::PublicOnly).expect("kept");
        assert_eq!(url.as_str(), "https://example.com/a");
        let url = first_target("http://127.0.0.1:9/a", Addresses::Any).expect("any address");
        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:9/a",
            "where any address is reached"
        );
    }

    #[test]
    fn a_redirect_is_held_to_what_the_first_address_is() {
        let from = first_target("https://example.com/a/b", Addresses::PublicOnly).expect("kept");
        let next = |location: &str| {
            next_target(&from, location, Addresses::PublicOnly).map(|url| url.to_string())
        };
        assert_eq!(next("../c"), Ok("https://example.com/c".to_owned()));
        assert_eq!(
            next("//example.org/x"),
            Ok("https://example.org/x".to_owned())
        );
        for location in [
            "//10.0.0.1/x",
            "https://127.0.0.1/",
            "https://[::1]:8080/",
            "https://169.254.169.254/",
            "https://[::ffff:10.0.0.1]/",
        ] {
            assert_eq!(next(location).map(|_| ()), NOT_PUBLIC, "{location}");
        }
        let refused = |reason| Err(TargetRefusal::Refused(reason));
        assert_eq!(
            next("http://example.org/").map(|_| ()),
            refused(Refusal::NotHttps)
        );
        assert_eq!(
            next("https://a:b@example.org/").map(|_| ()),
            refused(Refusal::Credentials)
        );
        assert_eq!(
            next("file:///etc/passwd").map(|_| ()),
            refused(Refusal::NoHost)
        );
    }
}

//! AWS Signature Version 4, made by AWS's own signer (`aws-sigv4`, the signing part of
//! the AWS SDK for Rust): the one implementation the server signs with. Amazon SES's API
//! v2 reads a signature from the `Authorization` header ([`header_signature`]); an
//! object store reads one from the query of a URL the server hands to someone who has
//! no key ([`presign_s3`]).
//! <https://docs.aws.amazon.com/IAM/latest/UserGuide/reference_sigv-create-signed-request.html>

use std::time::{Duration, SystemTime};

use aws_credential_types::Credentials;
use aws_sigv4::http_request::{
    PayloadChecksumKind, PercentEncodingMode, SignableBody, SignableRequest, SignatureLocation,
    SigningInstructions, SigningSettings, UriPathNormalizationMode, sign,
};
use aws_sigv4::sign::v4;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// The characters a query parameter keeps as they are: RFC 3986's unreserved.
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Who signs, and for what.
pub(crate) struct Signer<'a> {
    pub(crate) access_key_id: &'a str,
    pub(crate) secret_access_key: &'a str,
    /// The token of a temporary key, signed with the request.
    pub(crate) session_token: Option<&'a str>,
    pub(crate) region: &'a str,
    pub(crate) service: &'a str,
}

/// What of a request is signed: `url` as it goes out (its path already encoded), and
/// every header the request sends as it is here, `host` among them, with names in any
/// case.
pub(crate) struct Signed<'a> {
    pub(crate) method: &'a str,
    pub(crate) url: &'a str,
    pub(crate) headers: &'a [(&'a str, &'a str)],
}

/// A request that could not be signed: a URL or a header the signer does not read.
#[derive(Debug, thiserror::Error)]
#[error("the request could not be signed: {0}")]
pub(crate) struct SignError(String);

/// Signs `request` as `key` at `at` under `settings`.
fn instructions(
    key: &Signer<'_>,
    request: &Signed<'_>,
    body: SignableBody<'_>,
    settings: SigningSettings,
    at: SystemTime,
) -> Result<SigningInstructions, SignError> {
    let identity = Credentials::new(
        key.access_key_id,
        key.secret_access_key,
        key.session_token.map(str::to_owned),
        None,
        "fvoci",
    )
    .into();
    let params = v4::SigningParams::builder()
        .identity(&identity)
        .region(key.region)
        .name(key.service)
        .time(at)
        .settings(settings)
        .build()
        .map_err(|error| SignError(error.to_string()))?
        .into();
    let signable = SignableRequest::new(
        request.method,
        request.url,
        request.headers.iter().copied(),
        body,
    )
    .map_err(|error| SignError(error.to_string()))?;
    // The signer traces what it signs, and of a URL that is the query: the key's
    // identifier and the token of a temporary key. Nothing it logs is heard, whatever
    // level the log is set to.
    let signed =
        tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::new(), || {
            sign(signable, &params)
        });
    let (instructions, _signature) = signed
        .map_err(|error| SignError(error.to_string()))?
        .into_parts();
    Ok(instructions)
}

/// The headers that sign `request` with `body` as `key` at `at`, to send with it:
/// `x-amz-date` and `authorization` (and `x-amz-security-token` for a temporary key).
///
/// # Errors
///
/// [`SignError`] for a URL or a header the signer does not read.
pub(crate) fn header_signature(
    key: &Signer<'_>,
    request: &Signed<'_>,
    body: &[u8],
    at: SystemTime,
) -> Result<Vec<(String, String)>, SignError> {
    let mut settings = SigningSettings::default();
    settings.payload_checksum_kind = PayloadChecksumKind::NoHeader;
    let instructions = instructions(key, request, SignableBody::Bytes(body), settings, at)?;
    Ok(instructions
        .headers()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect())
}

/// The settings of a URL that lets its holder make a request until `expires_in` after
/// it is signed.
fn query_settings(expires_in: Duration) -> SigningSettings {
    let mut settings = SigningSettings::default();
    settings.signature_location = SignatureLocation::QueryParams;
    settings.expires_in = Some(expires_in);
    settings.payload_checksum_kind = PayloadChecksumKind::NoHeader;
    settings
}

/// `url` with the query of `instructions` added, every parameter encoded.
fn with_query(url: &str, instructions: &SigningInstructions) -> String {
    let mut signed = url.to_owned();
    let mut separator = if url.contains('?') { '&' } else { '?' };
    for (name, value) in instructions.params() {
        signed.push(separator);
        separator = '&';
        signed.extend(utf8_percent_encode(name, UNRESERVED));
        signed.push('=');
        signed.extend(utf8_percent_encode(value, UNRESERVED));
    }
    signed
}

/// The URL that lets its holder make `request` of an S3 bucket from `at` until
/// `expires_in` after it, and only with the headers it names, each with the value it has
/// here: S3 signs the path as it is written, once encoded, and no body
/// (`UNSIGNED-PAYLOAD`).
///
/// # Errors
///
/// [`SignError`] for a URL or a header the signer does not read.
pub(crate) fn presign_s3(
    key: &Signer<'_>,
    request: &Signed<'_>,
    expires_in: Duration,
    at: SystemTime,
) -> Result<String, SignError> {
    let mut settings = query_settings(expires_in);
    settings.percent_encoding_mode = PercentEncodingMode::Single;
    settings.uri_path_normalization_mode = UriPathNormalizationMode::Disabled;
    let instructions = instructions(key, request, SignableBody::UnsignedPayload, settings, at)?;
    Ok(with_query(request.url, &instructions))
}

/// AWS's signature test suite, as `awslabs/aws-c-auth` keeps it
/// (<https://github.com/awslabs/aws-c-auth/tree/main/tests/aws-signing-test-suite/v4>,
/// read 2026-11-14 for the header cases and 2026-12-10 for the query cases), and the
/// presigned URL of Amazon S3's documentation: what the server sends is what AWS says.
#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    const KEY: Signer<'static> = Signer {
        access_key_id: "AKIDEXAMPLE",
        secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY",
        session_token: None,
        region: "us-east-1",
        service: "service",
    };

    /// The suite's time, 2015-08-30T12:36:00Z.
    fn suite_time() -> SystemTime {
        UNIX_EPOCH + Duration::from_mins(24_015_636)
    }

    fn authorization(request: &Signed<'_>, body: &[u8]) -> String {
        let headers = header_signature(&KEY, request, body, suite_time()).expect("signed");
        let date = headers.iter().find(|(name, _)| name == "x-amz-date");
        assert_eq!(
            date.map(|(_, value)| value.as_str()),
            Some("20150830T123600Z")
        );
        headers
            .into_iter()
            .find_map(|(name, value)| (name == "authorization").then_some(value))
            .expect("an authorization header")
    }

    /// The query of a query case of the suite (an empty body, hashed), sorted: the suite
    /// writes its parameters in another order than the signer.
    fn suite_query(request: &Signed<'_>) -> Vec<String> {
        let instructions = instructions(
            &KEY,
            request,
            SignableBody::Bytes(b""),
            query_settings(Duration::from_hours(1)),
            suite_time(),
        )
        .expect("signed");
        let signed = with_query(request.url, &instructions);
        let (_, query) = signed.split_once('?').expect("a query");
        sorted(query)
    }

    fn sorted(query: &str) -> Vec<String> {
        let mut pairs: Vec<String> = query.split('&').map(str::to_owned).collect();
        pairs.sort();
        pairs
    }

    #[test]
    fn post_vanilla_signs_as_the_suite_says() {
        let request = Signed {
            method: "POST",
            url: "https://example.amazonaws.com/",
            headers: &[("Host", "example.amazonaws.com")],
        };
        assert_eq!(
            authorization(&request, b""),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=host;x-amz-date, \
             Signature=5da7c1a2acd57cee7505fc6676e4e544621c30862966e37dddb68e92efbe5d6b"
        );
    }

    #[test]
    fn post_x_www_form_urlencoded_signs_its_body_as_the_suite_says() {
        let request = Signed {
            method: "POST",
            url: "https://example.amazonaws.com/",
            headers: &[
                ("Content-Type", "application/x-www-form-urlencoded"),
                ("Host", "example.amazonaws.com"),
                ("Content-Length", "13"),
                (
                    "x-amz-content-sha256",
                    "9095672bbd1f56dfc5b65f3e153adc8731a4a654192329106275f4c7b24d0b6e",
                ),
            ],
        };
        assert_eq!(
            authorization(&request, b"Param1=value1"),
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=content-length;content-type;host;x-amz-content-sha256;x-amz-date, \
             Signature=d3875051da38690788ef43de4db0d8f280229d82040bfac253562e56c3f20e0b"
        );
    }

    #[test]
    fn get_vanilla_signs_its_query_as_the_suite_says() {
        let request = Signed {
            method: "GET",
            url: "https://example.amazonaws.com/",
            headers: &[("Host", "example.amazonaws.com")],
        };
        assert_eq!(
            suite_query(&request),
            sorted(
                "X-Amz-Algorithm=AWS4-HMAC-SHA256&\
                 X-Amz-Credential=AKIDEXAMPLE%2F20150830%2Fus-east-1%2Fservice%2Faws4_request&\
                 X-Amz-Date=20150830T123600Z&X-Amz-SignedHeaders=host&X-Amz-Expires=3600&\
                 X-Amz-Signature=e93c787ed7f371d5c6b165c1b38ede9550f4dce4144713e844b25b7192d3865d"
            )
        );
    }

    #[test]
    fn get_vanilla_query_order_key_case_sorts_its_parameters_as_the_suite_says() {
        let request = Signed {
            method: "GET",
            url: "https://example.amazonaws.com/?Param2=value2&Param1=value1",
            headers: &[("Host", "example.amazonaws.com")],
        };
        assert_eq!(
            suite_query(&request),
            sorted(
                "Param2=value2&Param1=value1&X-Amz-Algorithm=AWS4-HMAC-SHA256&\
                 X-Amz-Credential=AKIDEXAMPLE%2F20150830%2Fus-east-1%2Fservice%2Faws4_request&\
                 X-Amz-Date=20150830T123600Z&X-Amz-SignedHeaders=host&X-Amz-Expires=3600&\
                 X-Amz-Signature=86012e2c9ad4d77369f5d81c11f75158aae4f895a085212cc6d3f923d300bed5"
            )
        );
    }

    /// The presigned `GET` of Amazon S3's documentation
    /// (<https://docs.aws.amazon.com/AmazonS3/latest/API/sigv4-query-string-auth.html>, as
    /// `object_store` 0.14.2's test `signed_get_url` keeps its values).
    #[test]
    fn an_s3_presigned_get_signs_as_its_documentation_says() {
        let key = Signer {
            access_key_id: "AKIAIOSFODNN7EXAMPLE",
            secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            session_token: None,
            region: "us-east-1",
            service: "s3",
        };
        let request = Signed {
            method: "GET",
            url: "https://examplebucket.s3.amazonaws.com/test.txt",
            headers: &[("host", "examplebucket.s3.amazonaws.com")],
        };
        // 2013-05-24T00:00:00Z.
        let at = UNIX_EPOCH + Duration::from_hours(380_376);
        let url = presign_s3(&key, &request, Duration::from_hours(24), at).expect("signed");
        let (base, query) = url.split_once('?').expect("a query");
        assert_eq!(base, request.url);
        assert_eq!(
            sorted(query),
            sorted(
                "X-Amz-Algorithm=AWS4-HMAC-SHA256&\
                 X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&\
                 X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&\
                 X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
            )
        );
    }

    /// A signed upload's URL names every header an upload signs, and a temporary key's
    /// token goes with it.
    #[test]
    fn an_upload_url_signs_its_length_type_and_condition() {
        let key = Signer {
            session_token: Some("token+/="),
            region: "auto",
            service: "s3",
            ..KEY
        };
        let request = Signed {
            method: "PUT",
            url: "https://bucket.example/blobs/0193?partNumber=1&uploadId=a%2Bb",
            headers: &[
                ("host", "bucket.example"),
                ("content-length", "20"),
                ("content-type", "application/pdf"),
                ("if-none-match", "*"),
            ],
        };
        let url = presign_s3(&key, &request, Duration::from_mins(5), suite_time()).expect("signed");
        let query = sorted(url.split_once('?').expect("a query").1);
        for expected in [
            "partNumber=1",
            "uploadId=a%2Bb",
            "X-Amz-Expires=300",
            "X-Amz-SignedHeaders=content-length%3Bcontent-type%3Bhost%3Bif-none-match",
            "X-Amz-Security-Token=token%2B%2F%3D",
        ] {
            assert!(
                query.iter().any(|pair| pair == expected),
                "{expected} in {query:?}"
            );
        }
    }

    /// What a log at its most verbose holds of a presign and a header signature made
    /// with a temporary key.
    fn traced_signing() -> String {
        #[derive(Clone, Default)]
        struct Captured(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Captured {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().expect("lock").extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let captured = Captured::default();
        let writer = captured.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let key = Signer {
            access_key_id: "ASIATEMPORARYKEYID",
            session_token: Some("TemporarySessionToken"),
            region: "auto",
            service: "s3",
            ..KEY
        };
        let request = Signed {
            method: "PUT",
            url: "https://bucket.example/blobs/0193",
            headers: &[("host", "bucket.example"), ("content-length", "3")],
        };
        presign_s3(&key, &request, Duration::from_mins(5), suite_time()).expect("presigned");
        header_signature(&key, &request, b"abc", suite_time()).expect("signed");
        tracing::trace!("the log is written");
        String::from_utf8_lossy(&captured.0.lock().expect("lock")).into_owned()
    }

    #[test]
    fn a_signature_traced_at_any_level_carries_no_key_id_or_token() {
        let text = traced_signing();
        assert!(
            text.contains("the log is written"),
            "the log is written: {text}"
        );
        assert!(!text.contains("ASIATEMPORARYKEYID"), "no key ID: {text}");
        assert!(!text.contains("TemporarySessionToken"), "no token: {text}");
    }
}

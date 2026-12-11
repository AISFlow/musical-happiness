//! The settings of the S3 file backend, the object `file_storage_s3`, and the address a
//! browser reaches its bucket at for the uploads it signs.

use serde::Deserialize;

use super::UnreadKeys;

/// The settings of the S3 file backend, the object `file_storage_s3`.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct S3Config {
    /// The access key; empty to use the environment's credentials.
    pub access_key_id: String,
    /// The secret of the access key; empty with an empty access key.
    pub secret_access_key: String,
    /// The bucket files are stored in.
    pub bucket: String,
    /// A prefix put before every object key.
    pub key_prefix: String,
    /// The region of the bucket.
    pub region: String,
    /// The endpoint host, with port if needed; empty for AWS.
    pub endpoint: String,
    /// Whether to talk to the endpoint over TLS.
    pub https: bool,
    /// Whether to ask for server-side encryption of stored objects.
    pub server_side_encryption: bool,
    /// The request timeout in milliseconds; zero for the default.
    pub timeout_ms: i64,
    /// The URL of the bucket as a browser reaches it, under which an object's key is its
    /// path ([`PublicBucket`]); empty keeps every upload on the server.
    pub public_url: String,
    /// The keys of the object that no setting reads. Last: it takes what the others
    /// leave.
    #[serde(flatten)]
    #[cfg_attr(test, serde(skip_serializing))]
    pub unread: UnreadKeys,
}

/// The bucket as a browser reaches it: `public_url` read once. An object's URL is the
/// base followed by `/` and its key, the request a signed upload makes goes to `host`,
/// and the pages of the app may send to `origin` and nowhere else for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicBucket {
    /// `https://host[:port]`, as a `Content-Security-Policy` source names it.
    pub origin: String,
    /// The host and port a request names in its `Host` header (no default port).
    pub host: String,
    /// The origin and the path of the bucket, without a trailing `/`: empty for a bucket
    /// addressed by its own host, `/<bucket>` for one addressed by path.
    pub base: String,
    /// The path of the bucket as it goes out, without a trailing `/`.
    pub path: String,
}

impl PublicBucket {
    /// Reads `public_url`: an absolute `https` URL (or `http`, for a store on this
    /// machine) with no user, query or fragment; `None` when it is empty.
    ///
    /// # Errors
    ///
    /// Says what is wrong with a URL that is no such URL, never the URL itself.
    pub fn parse(public_url: &str) -> anyhow::Result<Option<Self>> {
        let raw = public_url.trim();
        if raw.is_empty() {
            return Ok(None);
        }
        let refused = |why: &str| anyhow::anyhow!("file_storage_s3.public_url {why}");
        let url = reqwest::Url::parse(raw).map_err(|_| refused("is no absolute URL"))?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err(refused("is no http or https URL"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(refused("names a user"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(refused("has a query or a fragment"));
        }
        let Some(name) = url.host_str() else {
            return Err(refused("names no host"));
        };
        let host = match url.port() {
            Some(port) => format!("{name}:{port}"),
            None => name.to_owned(),
        };
        let origin = format!("{}://{host}", url.scheme());
        if !is_policy_origin(&origin) {
            return Err(refused(
                "names a host a Content-Security-Policy cannot name",
            ));
        }
        let path = url.path().trim_end_matches('/').to_owned();
        Ok(Some(Self {
            base: format!("{origin}{path}"),
            origin,
            host,
            path,
        }))
    }
}

/// Whether `origin` is one origin a `Content-Security-Policy` source may name:
/// `http(s)://`, a host of letters, digits, `.` and `-` (or an IPv6 address in brackets),
/// and a port or none: nothing a policy reads as a separator or a wildcard. The public
/// URL is refused where its origin is not one, so that the policy of the app's pages can
/// always name it.
pub(crate) fn is_policy_origin(origin: &str) -> bool {
    let Some(host) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    !host.is_empty()
        && host.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':' | b'[' | b']')
        })
}

#[cfg(test)]
mod tests {
    use super::PublicBucket;

    #[test]
    fn a_bucket_is_reached_at_its_own_host_or_by_path() {
        let own = PublicBucket::parse("https://fvoci.abc.r2.cloudflarestorage.com/")
            .expect("a URL")
            .expect("set");
        assert_eq!(own.origin, "https://fvoci.abc.r2.cloudflarestorage.com");
        assert_eq!(own.base, own.origin);
        assert_eq!(own.path, "");
        let by_path = PublicBucket::parse("http://127.0.0.1:26952/fvoci-test")
            .expect("a URL")
            .expect("set");
        assert_eq!(by_path.origin, "http://127.0.0.1:26952");
        assert_eq!(by_path.host, "127.0.0.1:26952");
        assert_eq!(by_path.base, "http://127.0.0.1:26952/fvoci-test");
        assert_eq!(by_path.path, "/fvoci-test");
        assert_eq!(PublicBucket::parse(" ").expect("empty"), None);
    }

    #[test]
    fn a_public_url_that_could_widen_the_policy_is_refused() {
        for bad in [
            "fvoci.abc.r2.cloudflarestorage.com",
            "ftp://bucket.example",
            "https://user:pw@bucket.example",
            "https://bucket.example/?x=1",
            "https://bucket.example/#f",
            "https://bucket_test.example",
        ] {
            let error = PublicBucket::parse(bad).expect_err(bad);
            assert!(
                !error.to_string().contains("bucket.example"),
                "the error names no URL: {error}"
            );
        }
    }
}

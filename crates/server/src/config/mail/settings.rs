//! Mail transport settings, provider key structs, secret masking, and loopback checks.

use std::fmt;
use std::net::IpAddr;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer};

/// The way mail leaves the server; a value that is none of these is refused when the
/// configuration is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "lowercase")]
pub enum MailTransport {
    /// An SMTP relay (`smtp_*`), for servers installed by their users.
    Smtp,
    /// Cloudflare Email Service's REST API (`cloudflare_*`).
    Cloudflare,
    /// Amazon SES's API v2 (`ses_*`).
    Ses,
    /// OCI Email Delivery's HTTPS submission (`oci_*`).
    Oci,
}

impl MailTransport {
    /// The value of `mail_transport` that names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Smtp => "smtp",
            Self::Cloudflare => "cloudflare",
            Self::Ses => "ses",
            Self::Oci => "oci",
        }
    }
}

/// The keys of the way of sending, flattened into the main configuration file.
#[derive(Clone, Default, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct MailSettings {
    /// Whether a registration opens nothing until the link mailed to its address
    /// confirms it; needs a way of sending.
    pub email_verification: bool,
    /// `smtp`, `cloudflare`, `ses` or `oci`; empty for SMTP when `smtp_host` is set and
    /// no mail otherwise.
    #[serde(deserialize_with = "transport_or_none")]
    #[cfg_attr(test, serde(serialize_with = "transport_as_text"))]
    pub mail_transport: Option<MailTransport>,
    /// The scheme, host and port that the provider's requests go to instead of its own
    /// (a fake provider of the tests, another realm); empty for the provider's.
    pub mail_api_endpoint: String,
    /// The Cloudflare account whose Email Service sends.
    pub cloudflare_account_id: String,
    /// The API token; omitted from debug output.
    pub cloudflare_api_token: String,
    /// The AWS region whose SES sends (`us-east-1`).
    pub ses_region: String,
    /// The access key of the IAM user or role that may `ses:SendEmail`.
    pub ses_access_key_id: String,
    /// Its secret access key; omitted from debug output.
    pub ses_secret_access_key: String,
    /// The OCI region whose Email Delivery sends (`us-ashburn-1`).
    pub oci_region: String,
    /// The OCID of the tenancy.
    pub oci_tenancy: String,
    /// The OCID of the user whose API key signs.
    pub oci_user: String,
    /// The fingerprint of that API key (`12:34:…`).
    pub oci_fingerprint: String,
    /// The file of the API key's private half (PEM, unencrypted), read at the start;
    /// its contents are never shown.
    pub oci_private_key_file: String,
    /// The OCID of the compartment of the approved sender.
    pub oci_compartment: String,
}

impl fmt::Debug for MailSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailSettings")
            .field("email_verification", &self.email_verification)
            .field("mail_transport", &self.mail_transport)
            .field(
                "mail_api_endpoint",
                &shown_endpoint(&self.mail_api_endpoint),
            )
            .field("cloudflare_account_id", &self.cloudflare_account_id)
            .field("ses_region", &self.ses_region)
            .field("ses_access_key_id", &self.ses_access_key_id)
            .field("oci_region", &self.oci_region)
            .field("oci_tenancy", &self.oci_tenancy)
            .field("oci_user", &self.oci_user)
            .field("oci_fingerprint", &self.oci_fingerprint)
            .field("oci_private_key_file", &self.oci_private_key_file)
            .field("oci_compartment", &self.oci_compartment)
            .finish_non_exhaustive()
    }
}

fn transport_or_none<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<MailTransport>, D::Error> {
    let text = String::deserialize(deserializer)?;
    if text.is_empty() {
        return Ok(None);
    }
    MailTransport::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&text)).map(Some)
}

#[cfg(test)]
#[expect(
    clippy::ref_option,
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's serialize_with hands the field by reference"
)]
fn transport_as_text<S: serde::Serializer>(
    transport: &Option<MailTransport>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(transport.map_or("", MailTransport::as_str))
}

/// A secret of the configuration: shown as `<hidden>` by `Debug`.
#[derive(Clone)]
pub struct Secret(pub(super) String);

impl Secret {
    /// The secret itself, for the request it signs or authorizes.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// What Cloudflare Email Service needs.
#[derive(Debug, Clone)]
pub struct CloudflareKeys {
    /// Where the requests go: `https://api.cloudflare.com`, or `mail_api_endpoint`.
    pub endpoint: String,
    /// `cloudflare_account_id`.
    pub account_id: String,
    /// `cloudflare_api_token`.
    pub api_token: Secret,
}

/// What Amazon SES needs.
#[derive(Debug, Clone)]
pub struct SesKeys {
    /// Where the requests go: `https://email.{region}.amazonaws.com`, or
    /// `mail_api_endpoint`.
    pub endpoint: String,
    /// `ses_region`, which the signature names too.
    pub region: String,
    /// `ses_access_key_id`.
    pub access_key_id: String,
    /// `ses_secret_access_key`.
    pub secret_access_key: Secret,
}

/// What OCI Email Delivery needs; the key is read from its file when the server starts.
#[derive(Debug, Clone)]
pub struct OciKeys {
    /// Where the requests go:
    /// `https://cell0.submit.email.{region}.oci.oraclecloud.com`, or
    /// `mail_api_endpoint`.
    pub endpoint: String,
    /// `oci_tenancy`.
    pub tenancy: String,
    /// `oci_user`.
    pub user: String,
    /// `oci_fingerprint`.
    pub fingerprint: String,
    /// `oci_private_key_file`.
    pub private_key_file: PathBuf,
    /// `oci_compartment`.
    pub compartment: String,
}

/// The way mail leaves, with what it needs, as [`MailSettings::way`] reads it.
#[derive(Debug, Clone)]
pub enum Way {
    /// The SMTP relay of `smtp_*`.
    Smtp,
    /// Cloudflare Email Service.
    Cloudflare(CloudflareKeys),
    /// Amazon SES.
    Ses(SesKeys),
    /// OCI Email Delivery.
    Oci(OciKeys),
}

/// `mail_api_endpoint` as `Debug` shows it: not at all if it carries credentials,
/// which [`MailSettings::way`] refuses only later.
fn shown_endpoint(endpoint: &str) -> &str {
    match reqwest::Url::parse(endpoint) {
        Ok(url) if !url.username().is_empty() || url.password().is_some() => "<hidden>",
        _ if endpoint.contains('@') => "<hidden>",
        _ => endpoint,
    }
}

/// The address `url` names, if it is written as an address of this machine's
/// loopback (also one mapped into IPv6).
pub(in crate::config) fn loopback_address(url: &reqwest::Url) -> Option<IpAddr> {
    // A URL writes an IPv6 address in brackets, and an IPv4 one in its usual form.
    let address = url
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok()?
        .to_canonical();
    address.is_loopback().then_some(address)
}

/// Whether `url` names this machine: `localhost`, or a loopback or the unspecified
/// address (also one mapped into IPv6).
pub fn is_loopback_url(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if loopback_address(url).is_some() {
        true
    } else if let Ok(address) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        address.to_canonical().is_unspecified()
    } else {
        // The parser writes the name in lower case; a trailing dot names the same host.
        let name = host.trim_end_matches('.');
        name == "localhost" || name.ends_with(".localhost")
    }
}

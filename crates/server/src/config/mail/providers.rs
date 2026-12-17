//! Validation and resolution of mail transports (`smtp`, `cloudflare`, `ses`, `oci`).

use std::path::PathBuf;

use anyhow::bail;

use super::{CloudflareKeys, MailSettings, MailTransport, OciKeys, Secret, SesKeys, Way};
use crate::config::outbound;
use crate::config::smtp::SmtpSettings;

impl MailSettings {
    /// Whether mail is sent at all: a transport is named, or `smtp_host` is set.
    pub fn enabled(&self, smtp: &SmtpSettings) -> bool {
        self.mail_transport.is_some() || smtp.enabled()
    }

    /// Each provider's keys, with the transport that reads them and their values.
    fn provider_keys(&self) -> [(MailTransport, &'static str, &str); 11] {
        [
            (
                MailTransport::Cloudflare,
                "cloudflare_account_id",
                &self.cloudflare_account_id,
            ),
            (
                MailTransport::Cloudflare,
                "cloudflare_api_token",
                &self.cloudflare_api_token,
            ),
            (MailTransport::Ses, "ses_region", &self.ses_region),
            (
                MailTransport::Ses,
                "ses_access_key_id",
                &self.ses_access_key_id,
            ),
            (
                MailTransport::Ses,
                "ses_secret_access_key",
                &self.ses_secret_access_key,
            ),
            (MailTransport::Oci, "oci_region", &self.oci_region),
            (MailTransport::Oci, "oci_tenancy", &self.oci_tenancy),
            (MailTransport::Oci, "oci_user", &self.oci_user),
            (MailTransport::Oci, "oci_fingerprint", &self.oci_fingerprint),
            (
                MailTransport::Oci,
                "oci_private_key_file",
                &self.oci_private_key_file,
            ),
            (MailTransport::Oci, "oci_compartment", &self.oci_compartment),
        ]
    }

    /// Checks the way mail leaves ([`MailSettings::way`]), that outbound mail has
    /// `FVOCI_SECRET_KEY` to seal outbox secrets across restarts, and that a
    /// registration confirmed by mail has a way of sending.
    ///
    /// # Errors
    /// Returns the error of [`MailSettings::way`], one naming `FVOCI_SECRET_KEY` when
    /// outbound mail is enabled without a secret key, or one naming `email_verification`
    /// when it is on and no mail is sent.
    pub fn check(
        &self,
        smtp: &SmtpSettings,
        secret_key: Option<&crate::auth::sealed::SecretKey>,
    ) -> anyhow::Result<()> {
        match self.way(smtp)? {
            Some(_) if secret_key.is_none() => bail!(
                "mail is enabled, which needs {} (32 bytes, base64) to seal queued mail secrets \
                 across restarts",
                crate::config::SECRET_KEY_ENV,
            ),
            None if self.email_verification => bail!(
                "email_verification is on, but this server sends no mail: set mail_transport \
                 or smtp_host (FVOCI_MAIL_TRANSPORT, FVOCI_SMTP_HOST), or turn \
                 email_verification (FVOCI_EMAIL_VERIFICATION) off"
            ),
            _ => Ok(()),
        }
    }

    /// The way mail leaves, or `None` for no mail, with the sender (`mail_from`) checked
    /// for every way. Contacts nothing and reads no file.
    ///
    /// # Errors
    /// Returns an error naming the key that is missing, malformed, or set for a way that
    /// is not the chosen one; never a secret's value.
    pub fn way(&self, smtp: &SmtpSettings) -> anyhow::Result<Option<Way>> {
        let transport = match self.mail_transport {
            Some(transport) => transport,
            None if smtp.enabled() => MailTransport::Smtp,
            None => {
                self.refuse_unused(None)?;
                if !smtp.mail_from.is_empty() || !smtp.smtp_user.is_empty() {
                    bail!(
                        "smtp_host or mail_transport is required when mail settings are supplied"
                    );
                }
                return Ok(None);
            }
        };
        self.refuse_unused(Some(transport))?;
        if !fvoci_model::is_email_valid(&smtp.mail_from) {
            bail!("mail_from must be a single email address: the sender of all mail");
        }
        if transport != MailTransport::Smtp {
            refuse_relay(smtp, transport)?;
        }
        Ok(Some(match transport {
            MailTransport::Smtp => {
                if !smtp.enabled() {
                    bail!("mail_transport is \"smtp\", which needs smtp_host");
                }
                Way::Smtp
            }
            MailTransport::Cloudflare => self.cloudflare()?,
            MailTransport::Ses => self.ses()?,
            MailTransport::Oci => self.oci()?,
        }))
    }

    /// Cloudflare's way, from its keys.
    fn cloudflare(&self) -> anyhow::Result<Way> {
        let account_id = needed(
            MailTransport::Cloudflare,
            "cloudflare_account_id",
            &self.cloudflare_account_id,
        )?;
        let api_token = needed(
            MailTransport::Cloudflare,
            "cloudflare_api_token",
            &self.cloudflare_api_token,
        )?;
        shaped("cloudflare_account_id", account_id, |c| {
            c.is_ascii_alphanumeric()
        })?;
        secret_shaped("cloudflare_api_token", api_token)?;
        Ok(Way::Cloudflare(CloudflareKeys {
            endpoint: self.endpoint("https://api.cloudflare.com".to_owned())?,
            account_id: account_id.to_owned(),
            api_token: Secret(api_token.to_owned()),
        }))
    }

    /// SES's way, from its keys.
    fn ses(&self) -> anyhow::Result<Way> {
        let region = needed(MailTransport::Ses, "ses_region", &self.ses_region)?;
        let access_key_id = needed(
            MailTransport::Ses,
            "ses_access_key_id",
            &self.ses_access_key_id,
        )?;
        let secret_access_key = needed(
            MailTransport::Ses,
            "ses_secret_access_key",
            &self.ses_secret_access_key,
        )?;
        shaped("ses_region", region, is_region_char)?;
        shaped("ses_access_key_id", access_key_id, |c| {
            c.is_ascii_alphanumeric()
        })?;
        secret_shaped("ses_secret_access_key", secret_access_key)?;
        // A temporary key is good only with a session token, which this server
        // does not send: every request would be refused.
        if access_key_id.starts_with("ASIA") {
            bail!(
                "ses_access_key_id is a temporary key (ASIA…), which needs a session \
                 token; give the long-term key of an IAM user (AKIA…)"
            );
        }
        Ok(Way::Ses(SesKeys {
            endpoint: self.endpoint(format!("https://email.{region}.amazonaws.com"))?,
            region: region.to_owned(),
            access_key_id: access_key_id.to_owned(),
            secret_access_key: Secret(secret_access_key.to_owned()),
        }))
    }

    /// OCI's way, from its keys.
    fn oci(&self) -> anyhow::Result<Way> {
        let region = needed(MailTransport::Oci, "oci_region", &self.oci_region)?;
        let tenancy = needed(MailTransport::Oci, "oci_tenancy", &self.oci_tenancy)?;
        let user = needed(MailTransport::Oci, "oci_user", &self.oci_user)?;
        let fingerprint = needed(MailTransport::Oci, "oci_fingerprint", &self.oci_fingerprint)?;
        let private_key_file = needed(
            MailTransport::Oci,
            "oci_private_key_file",
            &self.oci_private_key_file,
        )?;
        let compartment = needed(MailTransport::Oci, "oci_compartment", &self.oci_compartment)?;
        shaped("oci_region", region, is_region_char)?;
        for (key, value) in [
            ("oci_tenancy", tenancy),
            ("oci_user", user),
            ("oci_compartment", compartment),
        ] {
            shaped(key, value, is_ocid_char)?;
        }
        // The console's form: the 16 bytes of the key's MD5, `xx:` in lower case.
        let pairs: Vec<&str> = fingerprint.split(':').collect();
        if pairs.len() != 16
            || !pairs.iter().all(|pair| {
                pair.len() == 2
                    && pair
                        .chars()
                        .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            })
        {
            bail!("oci_fingerprint must be 16 lower-case hexadecimal pairs joined by `:`");
        }
        Ok(Way::Oci(OciKeys {
            endpoint: self.endpoint(format!(
                "https://cell0.submit.email.{region}.oci.oraclecloud.com"
            ))?,
            tenancy: tenancy.to_owned(),
            user: user.to_owned(),
            fingerprint: fingerprint.to_owned(),
            private_key_file: PathBuf::from(private_key_file),
            compartment: compartment.to_owned(),
        }))
    }

    /// Refuses a provider's key, or the endpoint, set for a way that does not read it.
    fn refuse_unused(&self, transport: Option<MailTransport>) -> anyhow::Result<()> {
        let chosen = transport.map_or("not set", MailTransport::as_str);
        if let Some((_, key, _)) = self
            .provider_keys()
            .into_iter()
            .find(|(provider, _, value)| Some(*provider) != transport && !value.is_empty())
        {
            bail!("{key} is set, but mail_transport is {chosen:?}");
        }
        if !self.mail_api_endpoint.is_empty()
            && matches!(transport, None | Some(MailTransport::Smtp))
        {
            bail!("mail_api_endpoint is set, but mail_transport is {chosen:?}");
        }
        Ok(())
    }

    /// `mail_api_endpoint` when it is set, checked, or the provider's own `default`.
    /// Plain `http` goes to a loopback address only, written as one: the requests carry
    /// the provider's keys, and a name (`*.localhost`) is resolved by whatever the
    /// system asks.
    fn endpoint(&self, default: String) -> anyhow::Result<String> {
        if self.mail_api_endpoint.is_empty() {
            return Ok(default);
        }
        Ok(outbound::checked_address("mail_api_endpoint", &self.mail_api_endpoint)?.0)
    }
}

/// `value` of `key`, which `transport` needs.
fn needed<'a>(transport: MailTransport, key: &str, value: &'a str) -> anyhow::Result<&'a str> {
    if value.is_empty() {
        bail!(
            "mail_transport is \"{}\", which needs {key}",
            transport.as_str()
        );
    }
    Ok(value)
}

/// Refuses the relay's keys for a provider's `transport`: they would be passed over.
fn refuse_relay(smtp: &SmtpSettings, transport: MailTransport) -> anyhow::Result<()> {
    if smtp.enabled() || !smtp.smtp_user.is_empty() {
        bail!(
            "smtp_host and smtp_user are for mail_transport \"smtp\", not \"{}\"",
            transport.as_str()
        );
    }
    Ok(())
}

/// Whether `c` may be in the name of a region (`us-east-1`), which becomes a part of a
/// host name.
fn is_region_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'
}

/// Whether `c` may be in an OCID (`ocid1.tenancy.oc1..aaaa`), which becomes a part of
/// the key's name in a header and of a request's body.
fn is_ocid_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_')
}

/// Refuses a value with a character `allowed` does not take: these become parts of a
/// host name, a path or a header.
fn shaped(key: &str, value: &str, allowed: impl Fn(char) -> bool) -> anyhow::Result<()> {
    if value.chars().all(allowed) {
        Ok(())
    } else {
        bail!("{key} has a character it cannot have")
    }
}

/// Refuses a secret that is not printable ASCII without spaces, without saying which
/// character it was.
fn secret_shaped(key: &str, value: &str) -> anyhow::Result<()> {
    shaped(key, value, |c| c.is_ascii_graphic())
}

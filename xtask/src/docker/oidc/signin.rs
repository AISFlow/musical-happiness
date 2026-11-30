//! One sign-in, in the three places it goes through: fvoci says where to go
//! (`startOidcLogin`, or `startOidcTrial` for pending settings), the provider's page asks
//! for the person's name and password, and the browser comes back to fvoci with the
//! code. Each address is read as it is sent, none is followed for the browser.

use anyhow::{Context as _, Result, bail, ensure};

use super::Realm;
use super::browser::{Browser, Reply, form_action, parameter, query_of};
use super::keycloak::Keycloak;

/// How many pages of the provider a browser is sent through before the code: the sign-in
/// form, and a redirect or two.
const MOST_HOPS: usize = 6;

/// A sign-in that fvoci started: the address it sent the browser to.
#[derive(Debug)]
pub(super) struct Started {
    pub(super) authorization_url: String,
}

impl Started {
    /// Reads the answer of a start.
    pub(super) fn of(reply: &Reply) -> Result<Self> {
        let authorization_url = reply.json()?["authorizationUrl"]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("no authorizationUrl in {}", reply.excerpt()))?;
        Ok(Self { authorization_url })
    }

    /// What of the authorization request is the provider's to enforce or fvoci's to
    /// send: the code flow with PKCE (S256), a `state` and a `nonce` of their own, the
    /// client, and the address to come back to.
    ///
    /// # Errors
    ///
    /// Fails naming what is wrong with the address.
    pub(super) fn check(
        &self,
        keycloak: &Keycloak<'_>,
        realm: &Realm,
        redirect_uri: &str,
    ) -> Result<()> {
        let url = &self.authorization_url;
        let endpoint = format!("{}/protocol/openid-connect/auth?", keycloak.issuer(realm));
        ensure!(
            url.starts_with(&endpoint),
            "the browser is sent to {} and not to {endpoint}",
            url.split('?').next().unwrap_or_default()
        );
        let wanted = |name: &str, value: &str| {
            ensure!(
                parameter(url, name).as_deref() == Some(value),
                "the authorization request has no {name}={value}"
            );
            Ok::<(), anyhow::Error>(())
        };
        wanted("response_type", "code")?;
        wanted("client_id", realm.client_id)?;
        wanted("redirect_uri", redirect_uri)?;
        wanted("code_challenge_method", "S256")?;
        let longer = |name: &str, least: usize| {
            let value = parameter(url, name).unwrap_or_default();
            ensure!(
                value.len() >= least,
                "the authorization request's {name} is {} characters, fewer than {least}",
                value.len()
            );
            Ok::<(), anyhow::Error>(())
        };
        // 43 characters: the unpadded base64 of a SHA-256.
        longer("code_challenge", 43)?;
        longer("state", 16)?;
        longer("nonce", 16)?;
        ensure!(
            parameter(url, "scope")
                .is_some_and(|scope| scope.split(' ').any(|word| word == "openid")),
            "the authorization request does not ask for openid"
        );
        Ok(())
    }

    /// The `state` of the request.
    pub(super) fn state(&self) -> String {
        parameter(&self.authorization_url, "state").unwrap_or_default()
    }
}

/// Goes through the provider's pages as the person of `realm` and returns the address
/// the provider sends the browser back to, with the code in it.
///
/// A browser that already has a session of the provider is sent back without a form.
///
/// # Errors
///
/// Fails if the provider refuses the person, or sends the browser nowhere useful.
pub(super) fn at_provider(
    browser: &Browser,
    authorization_url: &str,
    realm: &Realm,
) -> Result<String> {
    let mut reply = browser.get(authorization_url)?;
    let mut sent_the_form = false;
    for _ in 0..MOST_HOPS {
        match reply.status {
            200 if !sent_the_form => {
                let action = form_action(&reply.body).with_context(|| {
                    format!(
                        "no sign-in form on the provider's page: {}",
                        reply.excerpt()
                    )
                })?;
                reply = browser.post_form(
                    &action,
                    &[
                        ("username", realm.username),
                        ("password", &realm.password),
                        ("credentialId", ""),
                    ],
                )?;
                sent_the_form = true;
            }
            200 => bail!("the provider showed its form again: {}", reply.excerpt()),
            302 | 303 => {
                let location = reply
                    .location
                    .take()
                    .context("a redirect of the provider with no Location")?;
                if location.starts_with(browser.base()) {
                    return Ok(location);
                }
                reply = browser.get(&location)?;
            }
            status => bail!("the provider answered {status}: {}", reply.excerpt()),
        }
    }
    bail!("the provider did not send the browser back in {MOST_HOPS} pages")
}

/// What the provider put in the address it sent the browser back to: the issuer of RFC 9207
/// and the `state` of the request, which must be fvoci's own, and a code.
///
/// # Errors
///
/// Fails if the issuer, the state or the code is not as it must be.
pub(super) fn check_coming_back(
    callback: &str,
    started: &Started,
    issuer: &str,
    redirect_uri: &str,
) -> Result<()> {
    ensure!(
        callback.starts_with(redirect_uri),
        "the provider sends the browser to {} and not to {redirect_uri}",
        callback.split('?').next().unwrap_or_default()
    );
    ensure!(
        parameter(callback, "iss").as_deref() == Some(issuer),
        "the provider's answer does not carry its issuer {issuer} (RFC 9207): {:?}",
        query_of(callback)
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
    );
    ensure!(
        parameter(callback, "state").as_deref() == Some(started.state().as_str()),
        "the provider's answer does not carry the state of the request"
    );
    ensure!(
        parameter(callback, "code").is_some_and(|code| !code.is_empty()),
        "the provider's answer carries no code"
    );
    Ok(())
}

/// Where fvoci sent a browser that came back, and whether it began a session.
#[derive(Debug)]
pub(super) struct Landing {
    pub(super) location: String,
}

impl Landing {
    /// Reads fvoci's answer to the browser's return: a redirect (303).
    pub(super) fn of(reply: &Reply) -> Result<Self> {
        ensure!(
            reply.status == 303,
            "the return answered {} and not 303: {}",
            reply.status,
            reply.excerpt()
        );
        let location = reply
            .location
            .clone()
            .context("the return was sent nowhere")?;
        Ok(Self { location })
    }

    /// The name of what went wrong, if the browser was sent to the login page with one.
    pub(super) fn error(&self) -> Option<String> {
        parameter(&self.location, "oidc_error")
            .or_else(|| parameter(&self.location, "oidc_pending_error"))
    }

    /// Fails if the sign-in went wrong, naming how.
    pub(super) fn succeeded(self) -> Result<Self> {
        if let Some(error) = self.error() {
            bail!("the sign-in ended in {error}");
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_names_the_error_of_the_login_page() {
        let failed = Landing {
            location: "http://localhost:1/login?org=o&oidc_error=oidc-state-invalid".to_owned(),
        };
        assert_eq!(failed.error().as_deref(), Some("oidc-state-invalid"));
        assert!(failed.succeeded().is_err());
        let ok = Landing {
            location: "http://localhost:1/".to_owned(),
        };
        assert!(ok.succeeded().is_ok());
        let pending = Landing {
            location: "http://localhost:1/org/o?oidc_pending_error=oidc-trial-stale".to_owned(),
        };
        assert_eq!(pending.error().as_deref(), Some("oidc-trial-stale"));
    }

    #[test]
    fn the_start_reads_the_address_and_the_state_of_the_request() {
        let reply = Reply {
            status: 200,
            location: None,
            body: r#"{"authorizationUrl":"https://idp.test/auth?state=abc&nonce=n"}"#.to_owned(),
        };
        let started = Started::of(&reply).expect("an address");
        assert_eq!(started.state(), "abc");
        let none = Reply {
            status: 200,
            location: None,
            body: "{}".to_owned(),
        };
        assert!(Started::of(&none).is_err());
    }
}

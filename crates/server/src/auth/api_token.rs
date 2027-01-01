//! Personal API tokens as a request presents them: told from a session token by their
//! prefix before anything is looked up, made of as many random bytes as a session
//! token, and stored by their digest alone.
//!
//! A token is a credential of its own kind. The lookups of sessions refuse it before
//! they look anything up ([`refused_as_session`]), so that a route that takes a session
//! takes no token: only the routes that say they do (`Delegated` of `crate::api`, and
//! the MCP server, `TokenCaller` of `crate::api::mcp`, which takes nothing else) take
//! one, and only from the `Authorization` header.
//!
//! How many requests a token sends is counted in memory ([`TokenLimits`]): of each
//! token, and of the tokens that reach one organization together.

use fvoci_model::{API_TOKEN_PREFIX, API_TOKEN_SHOWN_CHARS, ApiTokenScope};
use fvoci_store::{ByAgent, LiveApiToken};

use super::secret;
use crate::error::{AppError, Reason};

mod limits;

pub use limits::TokenLimits;

/// How many requests one token sends in a minute at most.
pub const TOKEN_REQUESTS_PER_MINUTE: u32 = 120;

/// How many requests the tokens that reach one organization send together in a minute
/// at most: five tokens' worth, so that one person's agents do not crowd out the rest.
pub const ORGANIZATION_TOKEN_REQUESTS_PER_MINUTE: u32 = 5 * TOKEN_REQUESTS_PER_MINUTE;

/// How seldom a token's use is written down: its list tells when it was last used to
/// within this much.
pub const USE_RECORDING_INTERVAL_MILLIS: i64 = 5 * 60 * 1000;

/// A token as it is made: the token itself, which is told once, the characters it is
/// shown by, and the digest it is stored under.
pub struct MadeToken {
    /// `fvoci_pat_` and 43 characters of the URL-safe base64 alphabet: 256 random bits.
    pub token: String,
    /// `fvoci_pat_` and the first characters after it.
    pub prefix: String,
    /// The digest it is stored and found under.
    pub digest: String,
}

impl std::fmt::Debug for MadeToken {
    /// Leaves out the token.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MadeToken")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

/// Makes a new token.
///
/// # Panics
///
/// Panics if the operating system cannot supply random bytes ([`secret::new_secret`]).
#[must_use]
pub fn make_token() -> MadeToken {
    let token = format!("{API_TOKEN_PREFIX}{}", secret::new_secret());
    let prefix = token[..API_TOKEN_PREFIX.len() + API_TOKEN_SHOWN_CHARS].to_owned();
    let digest = secret::token_digest(&token);
    MadeToken {
        token,
        prefix,
        digest,
    }
}

/// Whether a credential is a personal API token, by its prefix alone.
#[must_use]
pub fn is_api_token(credential: &str) -> bool {
    credential.starts_with(API_TOKEN_PREFIX)
}

/// Whether a personal API token is of the form every token made is
/// ([`make_token`]): one that is not stands for nobody, and is not looked up.
#[must_use]
pub fn is_well_formed(token: &str) -> bool {
    token.strip_prefix(API_TOKEN_PREFIX).is_some_and(|secret| {
        secret.len() == secret::SECRET_LENGTH
            && secret
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    })
}

/// The refusal of a personal API token where a session is looked up: a route that is
/// not open to tokens. A 403, so that a route that serves whoever has no session does
/// not take the token for nobody's.
#[must_use]
pub fn refused_as_session() -> AppError {
    AppError::forbidden("a personal API token does not open this")
        .with_reason(Reason::TokenForbiddenEndpoint)
}

/// The refusal of a token that reads only, sent to a route that writes.
#[must_use]
pub fn reads_only() -> AppError {
    AppError::forbidden("the personal API token reads only")
        .with_reason(Reason::TokenScopeInsufficient)
}

/// A day in milliseconds.
pub(crate) const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// The refusal of a token older than an organization that takes only sessions made
/// through its provider lets one be ([`Delegation::ends_within`]): its owner makes
/// another.
#[must_use]
pub fn past_its_days_there() -> AppError {
    AppError::unauthorized(
        "the personal API token is older than the organization lets one be: make another",
    )
    .with_reason(Reason::TokenExpiredForOrganization)
}

/// The refusal of a token, or of its making, in a workspace of an organization that
/// takes only sessions made through its provider and gives its workspaces to no token.
#[must_use]
pub fn disallowed_by_organization() -> AppError {
    AppError::forbidden("the organization gives its workspaces to no personal API token")
        .with_reason(Reason::ApiTokensDisallowed)
}

/// What a token gives an agent: to do as its owner may, with the content of the
/// workspaces it names, reading or writing as its scope says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delegation {
    /// The token that gives it, which what the agent writes is put down to.
    pub token_id: String,
    /// Its name, which what it writes is told and versioned under.
    pub name: String,
    /// What it may do.
    pub scope: ApiTokenScope,
    /// Whether it reaches its owner's own space (never its diaries).
    pub allow_personal_space: bool,
    /// Whether its owner is told of what it does.
    pub notify_self: bool,
    /// The provider of the session that made it, if it was made through one.
    pub origin_provider_id: Option<String>,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it ends, in milliseconds since the Unix epoch.
    pub expires_at: i64,
}

impl Delegation {
    /// The agent of the token, as what it writes names it.
    #[must_use]
    pub fn by_agent(&self) -> ByAgent<'_> {
        ByAgent {
            token_id: &self.token_id,
            token_name: &self.name,
            notify_self: self.notify_self,
        }
    }

    /// When the token ends in an organization that takes only sessions made through its
    /// provider: `days` after it was made at the latest, as such a session would, also
    /// for a token made to last longer before the organization began to take only those.
    #[must_use]
    pub fn ends_within(&self, days: u32) -> i64 {
        let most = i64::from(days).saturating_mul(DAY_MILLIS);
        self.expires_at.min(self.created_at.saturating_add(most))
    }
}

impl From<LiveApiToken> for Delegation {
    fn from(token: LiveApiToken) -> Self {
        Self {
            token_id: token.id,
            name: token.name,
            scope: token.scope,
            allow_personal_space: token.allow_personal_space,
            notify_self: token.notify_self,
            origin_provider_id: token.origin_provider_id,
            created_at: token.created_at,
            expires_at: token.expires_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_256_random_bits_behind_its_prefix_and_shown_by_six_more() {
        let made = make_token();
        assert!(is_api_token(&made.token));
        assert_eq!(
            made.token.len(),
            API_TOKEN_PREFIX.len() + secret::SECRET_LENGTH
        );
        assert_eq!(
            made.prefix.len(),
            API_TOKEN_PREFIX.len() + API_TOKEN_SHOWN_CHARS
        );
        assert!(made.token.starts_with(&made.prefix));
        assert_eq!(made.digest, secret::token_digest(&made.token));
        assert_ne!(make_token().token, made.token, "each is new");
        assert!(
            !format!("{made:?}").contains(&made.token),
            "nor is it printed"
        );
        assert!(!is_api_token("a-session-token"));
        assert!(is_well_formed(&made.token));
        assert!(!is_well_formed(&made.token[..made.token.len() - 1]));
        assert!(!is_well_formed(&format!(
            "{}!",
            &made.token[..made.token.len() - 1]
        )));
        assert!(!is_well_formed(&made.token[API_TOKEN_PREFIX.len()..]));
    }
}

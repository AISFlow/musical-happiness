//! The counts of the requests of tokens, kept in memory: of each token, of the tokens
//! that reach one organization together, of each known token that is valid no longer,
//! and of the tokens that stood for nobody, by the address they came from. The personal
//! API tokens have counts of their own, and so have the WebDAV tokens.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::limiter::AddressKey;
use super::{ORGANIZATION_TOKEN_REQUESTS_PER_MINUTE, TOKEN_REQUESTS_PER_MINUTE};
use crate::error::{AppError, Reason};

/// The window the requests are counted in.
const WINDOW: Duration = Duration::from_secs(60);

/// How many windows are kept at most; past that, those that ended are forgotten, and
/// while none has, a request that would need a new one is refused (429) until one has.
const MAX_WINDOWS: usize = 100_000;

/// How seldom the windows that ended are looked for while there are as many as are
/// kept: the look goes over all of them.
const SWEEP_INTERVAL: Duration = Duration::from_secs(1);

/// What the requests of tokens are counted by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Counted {
    Token(String),
    RevokedToken(String),
    Organization(String),
    /// The tokens that stood for nobody, by the address they came from.
    Guesses(AddressKey),
}

/// The requests of one key in the current window.
#[derive(Debug, Clone, Copy)]
struct Window {
    started: Instant,
    requests: u32,
}

/// The windows of the counts, and when those that ended were last looked for.
#[derive(Debug, Default)]
struct Windows {
    windows: HashMap<Counted, Window>,
    swept: Option<Instant>,
}

/// The counts of the requests of tokens: of each token, of the tokens that reach one
/// organization together, of each known token that is valid no longer, and of the
/// tokens that stood for nobody, by address.
///
/// The tokens that stand for nobody are counted apart from the attempts to sign in
/// (`LoginLimiter`): a client that sends a token that ended does not keep the people
/// of its address from signing in, nor do they keep it from being told so.
#[derive(Debug, Default)]
pub struct TokenLimits {
    windows: Mutex<Windows>,
    /// How many tokens that stand for nobody an address sends in a minute at most;
    /// `None` for no count by address (`login_address_attempts_per_minute` 0).
    guesses_per_minute: Option<u32>,
}

impl TokenLimits {
    /// Counts that let an address send `guesses_per_minute` tokens that stand for
    /// nobody in a minute; `None` for no count by address.
    #[must_use]
    pub fn new(guesses_per_minute: Option<u32>) -> Self {
        Self {
            windows: Mutex::default(),
            guesses_per_minute,
        }
    }

    /// Refuses a token from `address` at `now` before it is looked up, if the address
    /// sent as many tokens that stand for nobody as it may this minute.
    ///
    /// # Errors
    ///
    /// Returns 429 with how long to wait.
    pub fn admit_address(&self, address: Option<IpAddr>, now: Instant) -> Result<(), AppError> {
        let (Some(address), Some(limit)) = (address, self.guesses_per_minute) else {
            return Ok(());
        };
        let windows = self.windows();
        match windows
            .windows
            .get(&Counted::Guesses(AddressKey::from(address)))
        {
            Some(window) if window.holds(now) && window.requests >= limit => {
                Err(window.refusal(now))
            }
            _ => Ok(()),
        }
    }

    /// Counts a token from `address` at `now` that stands for nobody: once a request.
    pub fn count_guess(&self, address: Option<IpAddr>, now: Instant) {
        let (Some(address), Some(limit)) = (address, self.guesses_per_minute) else {
            return;
        };
        // The request is answered 401 whatever this says, so what `admit` answers is
        // dropped; `admit_address` refuses the address's next token once `limit` are
        // counted. While `MAX_WINDOWS` windows are live, `admit` counts no new address:
        // `admit_address` finds no window of it and lets its next token go on to the lookup.
        let _counted = self.admit(Counted::Guesses(AddressKey::from(address)), limit, now);
    }

    /// Counts a retry of a known inactive token against its own per-token budget so
    /// bulk-revoked retries do not block valid credentials from the same IP.
    ///
    /// # Errors
    ///
    /// Returns 429 with how long to wait if this inactive token exceeded the retry budget.
    pub fn admit_revoked_token(&self, token_id: &str, now: Instant) -> Result<(), AppError> {
        let Some(limit) = self.guesses_per_minute else {
            return Ok(());
        };
        self.admit(Counted::RevokedToken(token_id.to_owned()), limit, now)
    }

    /// Counts a request of the token at `now`.
    ///
    /// # Errors
    ///
    /// Returns 429 with the reason `token_rate_limited` and how long to wait, if the
    /// token sent as many as it may this minute.
    pub fn admit_token(&self, token_id: &str, now: Instant) -> Result<(), AppError> {
        self.admit(
            Counted::Token(token_id.to_owned()),
            TOKEN_REQUESTS_PER_MINUTE,
            now,
        )
    }

    /// Counts a request of a token to a workspace of the organization at `now`.
    ///
    /// # Errors
    ///
    /// Returns 429 as [`TokenLimits::admit_token`] does, if the organization's tokens
    /// sent as many as they may this minute.
    pub fn admit_organization(&self, org_id: &str, now: Instant) -> Result<(), AppError> {
        self.admit(
            Counted::Organization(org_id.to_owned()),
            ORGANIZATION_TOKEN_REQUESTS_PER_MINUTE,
            now,
        )
    }

    fn windows(&self) -> std::sync::MutexGuard<'_, Windows> {
        self.windows
            .lock()
            .expect("the windows are never held across a panic")
    }

    fn admit(&self, key: Counted, limit: u32, now: Instant) -> Result<(), AppError> {
        let mut windows = self.windows();
        if windows.windows.len() >= MAX_WINDOWS && !windows.windows.contains_key(&key) {
            let due = windows
                .swept
                .is_none_or(|swept| now.saturating_duration_since(swept) >= SWEEP_INTERVAL);
            if due {
                windows.windows.retain(|_, window| window.holds(now));
                windows.swept = Some(now);
            }
            if windows.windows.len() >= MAX_WINDOWS {
                // What is not counted is not let through: the soonest a window ends.
                return Err(AppError::quota_reached(
                    "too many requests of personal API tokens; try again later",
                    Reason::TokenRateLimited,
                    SWEEP_INTERVAL,
                ));
            }
        }
        let window = windows.windows.entry(key).or_insert(Window {
            started: now,
            requests: 0,
        });
        if !window.holds(now) {
            *window = Window {
                started: now,
                requests: 0,
            };
        }
        if window.requests >= limit {
            return Err(window.refusal(now));
        }
        window.requests += 1;
        Ok(())
    }
}

impl Window {
    /// Whether the window still counts at `now`.
    fn holds(self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) < WINDOW
    }

    /// The refusal of a request past the window's limit at `now`, with the wait until
    /// the window ends.
    fn refusal(self, now: Instant) -> AppError {
        let wait = WINDOW.saturating_sub(now.saturating_duration_since(self.started));
        AppError::quota_reached(
            "too many requests of personal API tokens; try again later",
            Reason::TokenRateLimited,
            wait,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    #[test]
    fn an_address_is_held_to_its_tokens_that_stand_for_nobody() {
        let limits = TokenLimits::new(Some(2));
        let (now, address) = (Instant::now(), Some(IpAddr::from([192, 0, 2, 1])));
        let other = Some(IpAddr::from([192, 0, 2, 2]));
        for _ in 0..2 {
            limits.admit_address(address, now).expect("admitted");
            limits.count_guess(address, now);
        }
        let refused = limits.admit_address(address, now).expect_err("held");
        assert_eq!(refused.reason(), Some(Reason::TokenRateLimited));
        limits.admit_address(other, now).expect("another address");
        limits
            .admit_token("t", now)
            .expect("a token's own count is apart");
        limits
            .admit_address(address, now + WINDOW)
            .expect("the next minute");
        let uncounted = TokenLimits::new(None);
        for _ in 0..3 {
            uncounted.count_guess(address, now);
        }
        uncounted
            .admit_address(address, now)
            .expect("not counted by address");
    }

    #[test]
    fn a_count_that_has_no_room_is_refused() {
        let limits = TokenLimits::default();
        let now = Instant::now();
        {
            let mut windows = limits.windows();
            for index in 0..MAX_WINDOWS {
                windows.windows.insert(
                    Counted::Token(index.to_string()),
                    Window {
                        started: now,
                        requests: 1,
                    },
                );
            }
        }
        let refused = limits.admit_token("new", now).expect_err("no room");
        assert_eq!(refused.reason(), Some(Reason::TokenRateLimited));
        limits
            .admit_token("0", now)
            .expect("a token counted already goes on");
        limits
            .admit_token("new", now + WINDOW)
            .expect("once the windows end, there is room");
    }

    #[test]
    fn a_token_sends_its_requests_of_a_minute_and_waits_for_the_next() {
        let limits = TokenLimits::default();
        let start = Instant::now();
        for _ in 0..TOKEN_REQUESTS_PER_MINUTE {
            limits.admit_token("t", start).expect("admitted");
        }
        let refused = limits
            .admit_token("t", start + Duration::from_secs(20))
            .expect_err("one too many");
        assert_eq!(refused.kind(), ErrorKind::RateLimited);
        assert_eq!(refused.reason(), Some(Reason::TokenRateLimited));
        limits
            .admit_token("other", start)
            .expect("another token counts for itself");
        limits
            .admit_token("t", start + WINDOW)
            .expect("the next minute");
    }

    #[test]
    fn the_tokens_of_an_organization_send_five_tokens_worth_together() {
        let limits = TokenLimits::default();
        let now = Instant::now();
        for _ in 0..ORGANIZATION_TOKEN_REQUESTS_PER_MINUTE {
            limits.admit_organization("o", now).expect("admitted");
        }
        assert!(limits.admit_organization("o", now).is_err());
        assert!(limits.admit_organization("p", now).is_ok());
    }
}

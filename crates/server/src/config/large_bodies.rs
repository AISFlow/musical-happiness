//! How many large JSON bodies the server reads and decodes at once.

use anyhow::bail;
use serde::Deserialize;

/// The default of `max_concurrent_large_bodies`: decoding a body of 12 MiB into a JSON
/// tree took 268.4 MB (21.3 times its length), and its buffer holds up to 16 MiB more (a
/// body that declares no length grows it by doubling), so eight take up to about 2.3 GB.
///
/// What keeping them costs a sender (`api::large_bodies`): a body that holds a permit
/// must come at 64 KiB a second on average (0.5 Mbit/s), counting the 64 KiB before it
/// took it, however its requests are sent; a request that takes a permit again pays
/// those 64 KiB for each second it holds it. The one exception is an account's grace,
/// ten seconds more for one of its bodies at a time, and none for 60 seconds once a body
/// needed it: 64 KiB keep a permit for 11 seconds once in 71. So an account keeps one
/// permit for at least about 55 KiB a second and its two for about 119 (59.5 each), and
/// four keep all eight for at least about 476 KiB a second (3.9 Mbit/s). As no more than
/// half the permits are lent a grace at once, more accounts do not make it much cheaper:
/// at least about 279 KiB a second (2.3 Mbit/s), four permits at the floor and four on
/// graces, however many.
/// A body that has come whole keeps its permit while its handler answers, which no
/// floor bounds: an AI route takes up to 25 seconds, for an AI call each.
pub(crate) const DEFAULT_MAX_CONCURRENT_LARGE_BODIES: u32 = 8;

/// The default of `max_concurrent_large_bodies_per_account`: two, so that one account
/// cannot take the whole server's.
pub(crate) const DEFAULT_MAX_CONCURRENT_LARGE_BODIES_PER_ACCOUNT: u32 = 2;

/// How many JSON bodies over 64 KiB are read and decoded at once (`api::large_bodies`),
/// flattened into [`super::Configuration`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct LargeBodySettings {
    /// How many the server reads and decodes at once; one more is answered 429
    /// (`large_bodies_busy`) with `Retry-After`. At least 1.
    pub max_concurrent_large_bodies: u32,
    /// How many of them one account, by a session or a personal API token, sends at
    /// once. At least 1.
    pub max_concurrent_large_bodies_per_account: u32,
}

impl Default for LargeBodySettings {
    fn default() -> Self {
        Self {
            max_concurrent_large_bodies: DEFAULT_MAX_CONCURRENT_LARGE_BODIES,
            max_concurrent_large_bodies_per_account:
                DEFAULT_MAX_CONCURRENT_LARGE_BODIES_PER_ACCOUNT,
        }
    }
}

impl LargeBodySettings {
    /// Checks that neither number turns the bodies off.
    pub(super) fn check(self) -> anyhow::Result<()> {
        if self.max_concurrent_large_bodies == 0 {
            bail!("max_concurrent_large_bodies must be at least 1");
        }
        if self.max_concurrent_large_bodies_per_account == 0 {
            bail!("max_concurrent_large_bodies_per_account must be at least 1");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Configuration;
    use super::*;

    /// The two numbers are 8 and 2 unless set, are set by the file or the environment,
    /// and turn nothing off: zero is refused.
    #[test]
    fn the_large_bodies_in_flight_are_eight_and_two_unless_set() {
        let no_env = |_: &str| None;
        let defaults = Configuration::parse("{}", no_env).expect("defaults");
        assert_eq!(defaults.large_bodies, LargeBodySettings::default());
        assert_eq!(
            (
                defaults.large_bodies.max_concurrent_large_bodies,
                defaults
                    .large_bodies
                    .max_concurrent_large_bodies_per_account
            ),
            (8, 2)
        );
        defaults.check().expect("the defaults are valid");

        let file = r#"{"max_concurrent_large_bodies": 5}"#;
        let env = |name: &str| {
            (name == "FVOCI_MAX_CONCURRENT_LARGE_BODIES_PER_ACCOUNT").then(|| "3".to_owned())
        };
        let set = Configuration::parse(file, env).expect("set");
        assert_eq!(
            set.large_bodies,
            LargeBodySettings {
                max_concurrent_large_bodies: 5,
                max_concurrent_large_bodies_per_account: 3,
            }
        );
        assert_eq!(
            set.unread_keys(),
            Vec::<String>::new(),
            "both keys are read"
        );

        for key in [
            "max_concurrent_large_bodies",
            "max_concurrent_large_bodies_per_account",
        ] {
            let error = Configuration::parse(&format!(r#"{{"{key}": 0}}"#), no_env)
                .expect("parsed")
                .check()
                .expect_err("zero is refused")
                .to_string();
            assert!(error.contains(key), "{key}: {error}");
        }
    }
}

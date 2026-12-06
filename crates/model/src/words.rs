//! Macro giving closed string-backed enums their `ALL`, `as_str`, `FromStr`, and `Display`.

/// Gives a closed set of words kept as text its `ALL`, its `as_str` and its `FromStr`.
/// A word refused is `$error` of the text, which is also given a `Display`; or, given
/// what the words are (`$what`), a `ParseComplianceValueError` naming that.
macro_rules! words {
    (@common $name:ident, $error:ty, $refused:expr, $($variant:ident => $word:literal),+) => {
        impl $name {
            /// Every value, in the order they are listed.
            pub const ALL: [Self; [$($word),+].len()] = [$(Self::$variant),+];

            /// How the store, the API, the logs and the metrics spell it.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $error;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                Self::ALL
                    .into_iter()
                    .find(|each| each.as_str() == text)
                    .ok_or_else(|| $refused(text))
            }
        }
    };
    ($name:ident, $error:ident, $($variant:ident => $word:literal),+ $(,)?) => {
        words!(@common $name, $error, |text: &str| $error(text.to_owned()), $($variant => $word),+);

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
    ($name:ident, $what:literal, $($variant:ident => $word:literal),+ $(,)?) => {
        words!(
            @common $name,
            $crate::compliance::ParseComplianceValueError,
            |text: &str| $crate::compliance::ParseComplianceValueError::new($what, text),
            $($variant => $word),+
        );
    };
}

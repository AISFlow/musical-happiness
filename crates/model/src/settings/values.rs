//! The values of the settings: the closed sets of words, the time zone and the language.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::Serialize;

use super::ParseSettingError;

/// Defines a setting whose values are a closed set of words.
macro_rules! word_setting {
    (
        $(#[doc = $doc:literal])*
        $name:ident { $($(#[$variant_meta:meta])* $variant:ident => $word:literal),+ $(,)? }
    ) => {
        $(#[doc = $doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
        pub enum $name {
            $(
                $(#[$variant_meta])*
                #[serde(rename = $word)]
                $variant,
            )+
        }

        impl $name {
            /// Every value, as it is written.
            pub const WORDS: &'static [&'static str] = &[$($word),+];

            /// The value as it is written.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $word,)+
                }
            }
        }

        // Written out and not derived: the derive reads the name of a variant where it
        // cannot read the `rename` this macro writes, and would list `Auto` where the
        // value is `auto`.
        impl utoipa::PartialSchema for $name {
            fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
                let description = [$($doc),*].map(str::trim).join("\n");
                utoipa::openapi::ObjectBuilder::new()
                    .schema_type(utoipa::openapi::schema::Type::String)
                    .enum_values(Some(Self::WORDS.iter().copied()))
                    .description(Some(description))
                    .into()
            }
        }

        impl utoipa::ToSchema for $name {
            fn name() -> std::borrow::Cow<'static, str> {
                std::borrow::Cow::Borrowed(stringify!($name))
            }
        }

        impl FromStr for $name {
            type Err = ParseSettingError;

            fn from_str(word: &str) -> Result<Self, ParseSettingError> {
                match word {
                    $($word => Ok(Self::$variant),)+
                    _ => Err(ParseSettingError),
                }
            }
        }
    };
}

word_setting! {
    /// The day a week starts on.
    WeekStart {
        /// As the device's locale has it.
        #[default]
        Auto => "auto",
        /// Weeks start on Sunday.
        Sunday => "sunday",
        /// Weeks start on Monday.
        Monday => "monday",
        /// Weeks start on Saturday.
        Saturday => "saturday",
    }
}

word_setting! {
    /// How the hours of a day are written. The names are those of the browsers' `Intl`.
    HourCycle {
        /// As the device's locale has it.
        #[default]
        Auto => "auto",
        /// 1 to 12, with a.m. and p.m.
        H12 => "h12",
        /// 0 to 23.
        H23 => "h23",
    }
}

word_setting! {
    /// The colors of the interface.
    Theme {
        /// As the device has it.
        #[default]
        Auto => "auto",
        /// Light colors, whatever the device has.
        Light => "light",
        /// Dark colors, whatever the device has.
        Dark => "dark",
    }
}

word_setting! {
    /// Where a card opens.
    CardOpen {
        /// In a dialog in the middle of the board.
        #[default]
        Center => "center",
        /// In a panel at the side of the board.
        Side => "side",
        /// As a page of its own.
        Full => "full",
    }
}

word_setting! {
    /// How much room the interface gives each thing.
    Density {
        /// As fits the device.
        #[default]
        Auto => "auto",
        /// Less room: more on the screen.
        Compact => "compact",
        /// More room.
        Comfortable => "comfortable",
    }
}

/// The time zone times are shown in: that of the device, or one by its IANA name.
///
/// A name is one the time zone database compiled into this build knows, spelled as the
/// database spells it (names are case-sensitive). Names the database keeps for
/// compatibility (`Asia/Calcutta`) are names too, and are kept as given. `Factory`, the
/// database's zone for "no time zone was set", is none.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct TimeZone(Option<String>);

impl TimeZone {
    /// The word for "the time zone of the device".
    pub const AUTO: &'static str = "auto";
    /// Maximum length in bytes of a time zone identifier accepted by the server.
    pub const MAX_LENGTH: usize = 64;

    /// The setting as it is written: `auto` or the name of the time zone.
    pub fn as_str(&self) -> &str {
        self.0.as_deref().unwrap_or(Self::AUTO)
    }

    /// The name of the time zone, or `None` where it is left to the device.
    pub(crate) fn name(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

impl FromStr for TimeZone {
    type Err = ParseSettingError;

    fn from_str(text: &str) -> Result<Self, ParseSettingError> {
        if text == Self::AUTO {
            Ok(Self(None))
        } else if is_time_zone_name(text) {
            Ok(Self(Some(text.to_owned())))
        } else {
            Err(ParseSettingError)
        }
    }
}

/// The database's zone of an installation whose time zone was never set: no place's.
const UNSET_ZONE: &str = "Factory";

/// Whether `name` is a time zone of the compiled-in database, spelled as it spells it.
/// The database is the bundled one by name, never the host's, whatever features of
/// `jiff` another crate turns on. It finds names whatever their case and names an
/// unknown zone as none, so a name is one only when the zone found has that very name.
fn is_time_zone_name(name: &str) -> bool {
    name.len() <= TimeZone::MAX_LENGTH
        && name != UNSET_ZONE
        && jiff::tz::TimeZoneDatabase::bundled()
            .get(name)
            .is_ok_and(|zone| zone.iana_name() == Some(name))
}

/// The language of the interface: that of the browser, or one by its language tag.
///
/// The server keeps no list of languages; it checks that a tag has the shape the
/// browsers' `Intl` reads (a Unicode BCP 47 locale identifier, `-` between subtags):
/// a language of 2–3 or 5–8 letters, then an optional script of 4 letters, an optional
/// region of 2 letters or 3 digits, variants of 5–8 letters and digits or a digit and 3
/// (none twice), extensions (a letter or digit other than `x`, then subtags of 2–8) and
/// private use (`x`, then subtags of 1–8) last. At most [`Language::MAX_LENGTH`]
/// characters. A tag is kept as given, case and all (`en-us` stays `en-us`; tags do not
/// differ by case).
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Language(Option<String>);

impl Language {
    /// The word for "the language of the browser".
    pub const AUTO: &'static str = "auto";
    /// The longest tag the server takes: room for a tag with a `-u-` extension, such as
    /// what `Intl.Locale` writes.
    pub const MAX_LENGTH: usize = 64;

    /// The setting as it is written: `auto` or the tag.
    pub fn as_str(&self) -> &str {
        self.0.as_deref().unwrap_or(Self::AUTO)
    }
}

/// Whether `tag` has the shape of a Unicode BCP 47 locale identifier.
fn is_locale_tag(tag: &str) -> bool {
    let letters = |s: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic())
    };
    let alphanumerics = |s: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    let mut subtags = tag.split('-').peekable();
    let language = subtags.next().unwrap_or_default();
    if !(letters(language, 2..=3) || letters(language, 5..=8)) {
        return false;
    }
    let _script = subtags.next_if(|s| letters(s, 4..=4));
    let is_region =
        |s: &&str| letters(s, 2..=2) || (s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()));
    let _region = subtags.next_if(is_region);
    let is_variant = |s: &&str| {
        alphanumerics(s, 5..=8)
            || (s.len() == 4 && s.as_bytes()[0].is_ascii_digit() && alphanumerics(s, 4..=4))
    };
    let mut variants = BTreeSet::new();
    while let Some(variant) = subtags.next_if(is_variant) {
        if !variants.insert(variant.to_ascii_lowercase()) {
            return false;
        }
    }
    let mut singletons = BTreeSet::new();
    while let Some(singleton) = subtags.next() {
        if !alphanumerics(singleton, 1..=1) || !singletons.insert(singleton.to_ascii_lowercase()) {
            return false;
        }
        let private = singleton.eq_ignore_ascii_case("x");
        let lengths = if private { 1..=8 } else { 2..=8 };
        let mut any = false;
        while subtags
            .next_if(|s| alphanumerics(s, lengths.clone()))
            .is_some()
        {
            any = true;
        }
        if !any {
            return false;
        }
        // Private use is last: whatever follows it is part of it.
        if private {
            return subtags.next().is_none();
        }
    }
    true
}

impl FromStr for Language {
    type Err = ParseSettingError;

    fn from_str(text: &str) -> Result<Self, ParseSettingError> {
        if text == Self::AUTO {
            Ok(Self(None))
        } else if text.len() <= Self::MAX_LENGTH && is_locale_tag(text) {
            Ok(Self(Some(text.to_owned())))
        } else {
            Err(ParseSettingError)
        }
    }
}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Language({})", self.as_str())
    }
}

impl Serialize for Language {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl fmt::Debug for TimeZone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TimeZone({})", self.as_str())
    }
}

impl Serialize for TimeZone {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for TimeZone {
    /// Reads `auto` or a name the time zone database knows ([`TimeZone::from_str`]);
    /// any other word is refused.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse()
            .map_err(|_| serde::de::Error::custom(format_args!("no time zone: {text}")))
    }
}

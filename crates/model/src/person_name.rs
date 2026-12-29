//! A person's name: its parts as they write it and in Latin letters, the name they
//! wrote to be shown by, which of these they are shown by, and their title and
//! credentials. The one rule of the name a person is shown by is here
//! ([`PersonName::shown`]); the web app's preview passes the same vectors
//! (`contracts/name-vectors.json`).

mod codes;

pub use codes::{Credential, NameShown, Title, UnknownCode};

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::JsonMap;
use crate::auth::{AuthParamError, DISPLAY_NAME_MAX_LENGTH, display_name};
use crate::refusal::{RefusalReason, Refusals};

/// The longest part of a name, in UTF-16 code units: as long as a display name.
pub const NAME_PART_MAX_LENGTH: usize = DISPLAY_NAME_MAX_LENGTH;

/// The most credentials a person lists.
pub const MAX_CREDENTIALS: usize = 3;

/// A person's name, every part of which may be empty.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PersonName {
    /// The given name, in the letters the person writes it in.
    pub first_name: String,
    /// The family name, in the letters the person writes it in.
    pub last_name: String,
    /// The given name in Latin letters.
    pub latin_first_name: String,
    /// The family name in Latin letters.
    pub latin_last_name: String,
    /// The name the person wrote to be shown by.
    pub custom_name: String,
    /// Which name the person is shown by.
    pub name_shown: NameShown,
    /// The title written before the name; `null` for none.
    pub title: Option<Title>,
    /// The degrees and qualifications written after the name, in the person's order: at
    /// most three, each once.
    pub credentials: Vec<Credential>,
}

impl PersonName {
    /// The name the person is shown by: the one they chose, or the next one down
    /// [`NameShown`]'s list when it is empty. Empty when that is the handle, which
    /// whoever shows the person then shows.
    ///
    /// The name as they write it is the family name and the given name: joined, family
    /// name first, when both are written in Hangul, Han or Kana alone ("김영환"), and
    /// the given name, a space and the family name otherwise ("Ana Lima"). The name in
    /// Latin letters is the given name, a space and the family name. A part that is
    /// empty, or white space alone, is left out.
    #[must_use]
    pub fn shown(&self) -> String {
        let start = NameShown::ALL
            .iter()
            .position(|&shown| shown == self.name_shown)
            .unwrap_or_default();
        NameShown::ALL[start..]
            .iter()
            .map(|&shown| match shown {
                NameShown::Name => self.full_name(),
                NameShown::LatinName => self.latin_name(),
                NameShown::CustomName => self.custom_name.trim().to_owned(),
                NameShown::Username => String::new(),
            })
            .find(|name| !name.is_empty())
            .unwrap_or_default()
    }

    /// The name as the person writes it, by the rule of [`PersonName::shown`].
    #[must_use]
    pub fn full_name(&self) -> String {
        let (first, last) = (self.first_name.trim(), self.last_name.trim());
        if is_east_asian(first) && is_east_asian(last) {
            format!("{last}{first}")
        } else {
            joined(first, last)
        }
    }

    /// The name in Latin letters: the given name, a space and the family name.
    #[must_use]
    pub fn latin_name(&self) -> String {
        joined(self.latin_first_name.trim(), self.latin_last_name.trim())
    }

    /// Whether `wanted`, in small letters, is in a part of the name, in the name as the
    /// person writes it or in Latin letters, or in the name they wrote to be shown by:
    /// what finds a person beside their handle.
    #[must_use]
    pub fn contains(&self, wanted: &str) -> bool {
        [
            self.full_name(),
            self.latin_name(),
            // Either order: "Kim Younghwan" finds "Younghwan Kim".
            joined(self.latin_last_name.trim(), self.latin_first_name.trim()),
            joined(self.last_name.trim(), self.first_name.trim()),
            self.custom_name.clone(),
        ]
        .iter()
        .any(|name| name.to_lowercase().contains(wanted))
    }

    /// The credentials as they are stored: their codes, a space between each.
    #[must_use]
    pub fn stored_credentials(&self) -> String {
        let codes: Vec<&str> = self.credentials.iter().map(|c| c.as_str()).collect();
        codes.join(" ")
    }

    /// The credentials from how they are stored; a code this build does not know is
    /// left out.
    #[must_use]
    pub fn credentials_from_stored(stored: &str) -> Vec<Credential> {
        stored
            .split_whitespace()
            .filter_map(|code| code.parse().ok())
            .collect()
    }

    /// Applies what `change` names, leaving the rest as it is.
    pub fn apply(&mut self, change: &PersonNameChange) {
        let PersonNameChange {
            first_name,
            last_name,
            latin_first_name,
            latin_last_name,
            custom_name,
            name_shown,
            title,
            credentials,
        } = change;
        for (part, changed) in [
            (&mut self.first_name, first_name),
            (&mut self.last_name, last_name),
            (&mut self.latin_first_name, latin_first_name),
            (&mut self.latin_last_name, latin_last_name),
            (&mut self.custom_name, custom_name),
        ] {
            if let Some(changed) = changed {
                part.clone_from(changed);
            }
        }
        if let Some(shown) = name_shown {
            self.name_shown = *shown;
        }
        if let Some(title) = title {
            self.title = *title;
        }
        if let Some(credentials) = credentials {
            self.credentials.clone_from(credentials);
        }
    }

    /// The parts of a name from what a provider says of the person when their account
    /// is made: each kept only if it is one a person may give, else left empty. Shown
    /// by the given and family name when both came through, else by the provider's
    /// whole name, so that half a name is not what others see.
    #[must_use]
    pub fn from_provider(
        name: Option<&str>,
        given_name: Option<&str>,
        family_name: Option<&str>,
    ) -> Self {
        let read = |raw: Option<&str>| raw.and_then(|raw| display_name(raw).ok());
        let first_name = read(given_name).unwrap_or_default();
        let last_name = read(family_name).unwrap_or_default();
        let name_shown = if first_name.is_empty() || last_name.is_empty() {
            NameShown::CustomName
        } else {
            NameShown::Name
        };
        Self {
            first_name,
            last_name,
            custom_name: read(name).unwrap_or_default(),
            name_shown,
            ..Self::default()
        }
    }
}

/// Joins a given name and a family name with a space; either alone if the other is
/// empty.
fn joined(first: &str, last: &str) -> String {
    match (first.is_empty(), last.is_empty()) {
        (false, false) => format!("{first} {last}"),
        (false, true) => first.to_owned(),
        _ => last.to_owned(),
    }
}

/// Whether `part` has a letter of Hangul, Han or Kana and no letter of another script.
fn is_east_asian(part: &str) -> bool {
    let mut any = false;
    for c in part.chars() {
        if is_east_asian_char(c) {
            any = true;
        } else if c.is_alphabetic() {
            return false;
        }
    }
    any
}

/// The blocks of Hangul, Han and Kana; the web app's preview has the same
/// (`person-names.ts`).
const EAST_ASIAN: [std::ops::RangeInclusive<char>; 14] = [
    '\u{1100}'..='\u{11FF}',
    '\u{3005}'..='\u{3007}',
    '\u{3040}'..='\u{309F}',
    '\u{30A0}'..='\u{30FF}',
    '\u{3130}'..='\u{318F}',
    '\u{31F0}'..='\u{31FF}',
    '\u{3400}'..='\u{4DBF}',
    '\u{4E00}'..='\u{9FFF}',
    '\u{A960}'..='\u{A97F}',
    '\u{AC00}'..='\u{D7FF}',
    '\u{F900}'..='\u{FAFF}',
    '\u{FF66}'..='\u{FF9F}',
    '\u{FFA0}'..='\u{FFDC}',
    '\u{20000}'..='\u{323AF}',
];

fn is_east_asian_char(c: char) -> bool {
    EAST_ASIAN.iter().any(|range| range.contains(&c))
}

/// What a person changes of their name. A member left out stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PersonNameChange {
    /// The given name as they write it.
    pub first_name: Option<String>,
    /// The family name as they write it.
    pub last_name: Option<String>,
    /// The given name in Latin letters.
    pub latin_first_name: Option<String>,
    /// The family name in Latin letters.
    pub latin_last_name: Option<String>,
    /// The name they wrote to be shown by.
    pub custom_name: Option<String>,
    /// Which name they are shown by.
    pub name_shown: Option<NameShown>,
    /// The title; `Some(None)` for none.
    pub title: Option<Option<Title>>,
    /// The credentials, replacing those there were.
    pub credentials: Option<Vec<Credential>>,
}

impl PersonNameChange {
    /// Reads the change from the members of a request body. A part of the name is a
    /// string or `null` (empty), read as [`display_name`] reads a display name;
    /// `nameShown` a code of [`NameShown`]; `title` a code of [`Title`] or `null`;
    /// `credentials` a list of at most [`MAX_CREDENTIALS`] codes of [`Credential`], each
    /// once, or `null` (none).
    ///
    /// # Errors
    ///
    /// Returns every member that is no such member or is refused, not the first alone.
    pub fn from_members(members: &JsonMap) -> Result<Self, Refusals> {
        let mut change = Self::default();
        let mut refused = Refusals::new();
        for (name, value) in members {
            let part = match name.as_str() {
                "firstName" => Some(("firstName", &mut change.first_name)),
                "lastName" => Some(("lastName", &mut change.last_name)),
                "latinFirstName" => Some(("latinFirstName", &mut change.latin_first_name)),
                "latinLastName" => Some(("latinLastName", &mut change.latin_last_name)),
                "customName" => Some(("customName", &mut change.custom_name)),
                _ => None,
            };
            if let Some((field, part)) = part {
                match name_part(field, value) {
                    Ok(read) => *part = Some(read),
                    Err(error) => refused.push(error.into()),
                }
                continue;
            }
            match name.as_str() {
                // Always one of the list: `null` leaves the choice as it is.
                "nameShown" if value.is_null() => {}
                "nameShown" => change.name_shown = read_code(&mut refused, name, value),
                "title" if value.is_null() => change.title = Some(None),
                "title" => change.title = read_code(&mut refused, name, value).map(Some),
                "credentials" => change.credentials = read_credentials(&mut refused, value),
                other => refused.refuse(other, RefusalReason::Unknown, "unknown member"),
            }
        }
        refused.into_result().map(|()| change)
    }

    /// Whether the change changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Reads the part of a name in the member `field`: a string as [`display_name`] reads
/// one, or `null` for none.
fn name_part(field: &'static str, value: &serde_json::Value) -> Result<String, AuthParamError> {
    let raw = match value {
        serde_json::Value::Null => return Ok(String::new()),
        serde_json::Value::String(raw) => raw,
        _ => {
            return Err(AuthParamError::new(
                field,
                RefusalReason::Invalid,
                format!("{field} must be a string or null"),
            ));
        }
    };
    display_name(raw).map_err(|error| {
        let message = match error.reason() {
            RefusalReason::TooLong => {
                format!("{field} has at most {NAME_PART_MAX_LENGTH} characters")
            }
            _ => format!(
                "{field} has no control characters, and none that show nothing or turn the \
                 text around"
            ),
        };
        AuthParamError::new(field, error.reason(), message)
    })
}

/// Reads a code of a list from the member `member`, or refuses it.
fn read_code<T: FromStr>(
    refused: &mut Refusals,
    member: &str,
    value: &serde_json::Value,
) -> Option<T> {
    let read = value.as_str().and_then(|code| code.parse().ok());
    if read.is_none() {
        refused.refuse(
            member,
            RefusalReason::Invalid,
            format!("{member} must be a code of its list"),
        );
    }
    read
}

/// Reads the list of credentials, or refuses what is wrong with it.
fn read_credentials(refused: &mut Refusals, value: &serde_json::Value) -> Option<Vec<Credential>> {
    let items = match value {
        serde_json::Value::Null => return Some(Vec::new()),
        serde_json::Value::Array(items) => items,
        _ => {
            refused.refuse(
                "credentials",
                RefusalReason::Invalid,
                "credentials must be a list of codes or null",
            );
            return None;
        }
    };
    if items.len() > MAX_CREDENTIALS {
        refused.refuse(
            "credentials",
            RefusalReason::TooLong,
            format!("credentials has at most {MAX_CREDENTIALS} codes"),
        );
        return None;
    }
    let mut read = Vec::with_capacity(items.len());
    let mut wrong = false;
    for (index, item) in items.iter().enumerate() {
        let at = format!("/credentials/{index}");
        match item.as_str().map(str::parse::<Credential>) {
            Some(Ok(code)) if read.contains(&code) => {
                refused.refuse_at(at, RefusalReason::Invalid, "a credential is listed once");
                wrong = true;
            }
            Some(Ok(code)) => read.push(code),
            _ => {
                refused.refuse_at(
                    at,
                    RefusalReason::Invalid,
                    "a credential is a code of its list",
                );
                wrong = true;
            }
        }
    }
    (!wrong).then_some(read)
}

#[cfg(test)]
mod tests;

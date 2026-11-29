//! The values bound to the placeholders of a statement ([`Param`]), and identifiers
//! ([`Id`], [`OptId`]), which bind as the database keeps them ([`Bound`]).

use fvoci_model::is_id;
use sqlx::types::Uuid;

use crate::error::StoreError;

/// A query parameter.
#[derive(Debug, Clone)]
pub(crate) enum Param {
    Text(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    /// JSON text bound to a `json` column (`TEXT` on SQLite).
    Json(String),
    /// JSON text bound to a `jsonb` column (`TEXT` on SQLite).
    Jsonb(String),
    /// An identifier, bound to a `uuid` column (`TEXT` on SQLite). `None` binds `NULL`.
    Id(Option<Uuid>),
    /// JSON text for a `jsonb` column (`TEXT` on SQLite) that may be `NULL`. `None`
    /// binds `NULL`.
    OptJsonb(Option<String>),
    /// An integer that may be `NULL`.
    OptInt(Option<i64>),
    /// Text that may be `NULL`.
    OptText(Option<String>),
    /// Bytes, bound to a `bytea` column (`BLOB` on SQLite).
    Bytes(Vec<u8>),
}

/// An identifier as a query parameter.
///
/// The value is whatever a caller was given: text that is not an identifier (see
/// [`fvoci_model::is_id`]) names nothing. A statement that reads then finds no row
/// under it, and one that writes is refused with [`StoreError::InvalidId`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Id<'a>(pub(crate) &'a str);

/// A reference that may be absent, as a query parameter: the empty string binds `NULL`,
/// anything else is bound as [`Id`] binds it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OptId<'a>(pub(crate) &'a str);

/// A parameter of a statement, and whether it carried text that is no identifier where
/// one was needed.
#[derive(Debug, Clone)]
pub(crate) struct Bound {
    pub(super) param: Param,
    pub(super) invalid_id: Option<String>,
}

impl<T: Into<Param>> From<T> for Bound {
    fn from(value: T) -> Self {
        Self {
            param: value.into(),
            invalid_id: None,
        }
    }
}

impl From<Id<'_>> for Bound {
    fn from(Id(text): Id<'_>) -> Self {
        if is_id(text)
            && let Ok(uuid) = Uuid::try_parse(text)
        {
            return Self {
                param: Param::Id(Some(uuid)),
                invalid_id: None,
            };
        }
        // No row has the nil identifier: it is no identifier itself, so no write stores
        // it. A query bound to it matches nothing.
        Self {
            param: Param::Id(Some(Uuid::nil())),
            invalid_id: Some(text.to_owned()),
        }
    }
}

impl From<&Id<'_>> for Bound {
    fn from(id: &Id<'_>) -> Self {
        Self::from(*id)
    }
}

impl From<OptId<'_>> for Bound {
    fn from(OptId(text): OptId<'_>) -> Self {
        if text.is_empty() {
            Self {
                param: Param::Id(None),
                invalid_id: None,
            }
        } else {
            Self::from(Id(text))
        }
    }
}

impl From<&str> for Param {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<&String> for Param {
    fn from(value: &String) -> Self {
        Self::Text(value.clone())
    }
}

impl From<String> for Param {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<i64> for Param {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<f64> for Param {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

impl From<bool> for Param {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl Param {
    /// A JSON value for a `json` column.
    pub(crate) fn json(value: &impl serde::Serialize) -> Result<Self, StoreError> {
        Ok(Self::Json(to_json_text(value)?))
    }

    /// A JSON value for a `jsonb` column that may be `NULL`: `None` binds `NULL`.
    pub(crate) fn opt_jsonb<T: serde::Serialize>(value: Option<&T>) -> Result<Self, StoreError> {
        Ok(Self::OptJsonb(value.map(to_json_text).transpose()?))
    }

    /// A JSON value for a `jsonb` column.
    pub(crate) fn jsonb(value: &impl serde::Serialize) -> Result<Self, StoreError> {
        Ok(Self::Jsonb(to_json_text(value)?))
    }
}

pub(crate) fn to_json_text(value: &impl serde::Serialize) -> Result<String, StoreError> {
    serde_json::to_string(value).map_err(|error| StoreError::Corrupt {
        column: "(parameter)",
        reason: error.to_string(),
    })
}

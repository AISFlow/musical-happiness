//! Decoding request bodies.
//!
//! A body that is not the JSON a route expects is a bad request (400), whatever is wrong
//! with it: not JSON at all, the wrong type, `null`, a member of the wrong type.

use std::fmt;

use fvoci_model::journal::{JournalEntryPatch, NewJournalEntry};
use fvoci_model::{Body, BodyChange, BodyError, DiaryEntryPatch, JsonMap};
use serde::Deserialize;
use serde::de::{self, DeserializeOwned, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::error::AppError;

/// The JSON Pointer to the fields of a block, where the store names what it refuses of
/// them: a request that sends them under another member moves the refusal there
/// ([`AppError::moved`]).
pub(crate) const BLOCK_FIELDS: &str = "/fields";

/// Decodes a JSON request body.
///
/// # Errors
///
/// Returns a bad request if the body is not the expected JSON.
pub(crate) fn decode_json<T: DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    serde_json::from_slice(body).map_err(AppError::bad_request)
}

/// Returns the JSON object that a request body must be.
///
/// # Errors
///
/// Returns a bad request for anything else, `null` included.
pub(crate) fn json_object(body: Value) -> Result<JsonMap, AppError> {
    match body {
        Value::Object(object) => Ok(object),
        _ => Err(not_an_object()),
    }
}

/// The refusal of a body that is JSON, but no object.
fn not_an_object() -> AppError {
    AppError::bad_request("the request body is not a JSON object")
}

/// Decodes a request body that must be a JSON object.
///
/// Decoding a body into a [`Value`] first takes about 16 times its length, so the body
/// is read as JSON without keeping it ([`Checked`]), and then decoded straight into `T`.
/// It is checked to be an object first: a record type takes a JSON array too, as its
/// members in order. A body `T` refuses that way is decoded again through a [`Value`],
/// as [`decode_object_with`] decodes, so that the answer stays what it was: the error of
/// the first member in the order of their names, without a position, and a member sent
/// twice taken at its last value.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with the expected members.
pub(crate) fn decode_object<T: DeserializeOwned>(body: &[u8]) -> Result<T, AppError> {
    serde_json::from_slice::<Checked>(body).map_err(AppError::bad_request)?;
    if body.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
        return Err(not_an_object());
    }
    if let Ok(decoded) = serde_json::from_slice(body) {
        return Ok(decoded);
    }
    // Refused, or a member sent twice: answered as before, whatever it costs.
    let (decoded, ()) = decode_object_with(body, |_| ())?;
    Ok(decoded)
}

/// JSON read whole and kept nowhere: what a [`Value`] would refuse is refused, with the
/// same error at the same place (strings are read as strings, so that a lone surrogate
/// or a byte that is no UTF-8 is refused, as [`de::IgnoredAny`] would not), and nothing
/// is built.
struct Checked;

impl<'de> Deserialize<'de> for Checked {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Checked)
    }
}

impl<'de> Visitor<'de> for Checked {
    type Value = Self;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any JSON")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self, E> {
        Ok(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self, A::Error> {
        while items.next_element::<Self>()?.is_some() {}
        Ok(self)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<Self, A::Error> {
        while members.next_entry::<Self, Self>()?.is_some() {}
        Ok(self)
    }
}

/// Decodes a request body that must be a JSON object, after `prepare` had a look at its
/// members and a chance to change them.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with the expected members.
pub(crate) fn decode_object_with<T: DeserializeOwned, R>(
    body: &[u8],
    prepare: impl FnOnce(&mut JsonMap) -> R,
) -> Result<(T, R), AppError> {
    let mut object = json_object(decode_json(body)?)?;
    let prepared = prepare(&mut object);
    let decoded = serde_json::from_value(Value::Object(object)).map_err(AppError::bad_request)?;
    Ok((decoded, prepared))
}

/// The refusal of a body that may not be stored, naming `body`: the node of the
/// document that is refused, where it is one node (the first; a document may have
/// thousands), else the document.
fn body_refused(error: BodyError) -> AppError {
    AppError::from_body_error("body", error)
}

/// Decodes a request body that must be a JSON object and may carry a document under
/// `body`. The document is checked apart from the rest, so that its refusal names it
/// (`errors` names `/body`). Returns what the member asks for: [`BodyChange::Keep`] if it was
/// left out.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with the expected members, or
/// its document may not be stored.
pub(crate) fn decode_with_document<T: DeserializeOwned>(
    body: &[u8],
) -> Result<(T, BodyChange), AppError> {
    let (decoded, document) = decode_object_with(body, |members| members.remove("body"))?;
    let change = match document {
        None => BodyChange::Keep,
        Some(value) => BodyChange::parse(value).map_err(body_refused)?,
    };
    Ok((decoded, change))
}

/// Decodes a [`DiaryEntryPatch`] request body, checking `body` (at `/body`) and
/// `appendBody` (at `/appendBody`) separately and refusing requests that send both keys
/// in the same patch.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with valid patch fields, if
/// both `body` and `appendBody` are present, or if either document fails body checks.
pub(crate) fn decode_diary_entry_patch(body: &[u8]) -> Result<DiaryEntryPatch, AppError> {
    let (mut patch, (document, appended)): (DiaryEntryPatch, (Option<Value>, Option<Value>)) =
        decode_object_with(body, |members| {
            (members.remove("body"), members.remove("appendBody"))
        })?;
    if document.is_some() && appended.is_some() {
        return Err(AppError::bad_request(
            "`body` and `appendBody` cannot be sent in the same patch",
        )
        .with_field("appendBody"));
    }
    patch.body = match document {
        None => BodyChange::Keep,
        Some(value) => BodyChange::parse(value).map_err(body_refused)?,
    };
    patch.append_body = match appended {
        None => None,
        Some(value) => {
            Body::parse(value).map_err(|error| AppError::from_body_error("appendBody", error))?
        }
    };
    Ok(patch)
}

/// Decodes a [`NewJournalEntry`] request body, validating its optional `body` at `/body`.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with valid fields or its
/// document fails body checks.
pub(crate) fn decode_new_journal_entry(body: &[u8]) -> Result<NewJournalEntry, AppError> {
    let (mut entry, document): (NewJournalEntry, Option<Value>) =
        decode_object_with(body, |members| members.remove("body"))?;
    entry.body = match document {
        None | Some(Value::Null) => None,
        Some(value) => Body::parse(value).map_err(body_refused)?,
    };
    Ok(entry)
}

/// Decodes a [`JournalEntryPatch`] request body, checking `body` (at `/body`) and
/// `appendBody` (at `/appendBody`) separately and refusing patches that send both keys.
///
/// # Errors
///
/// Returns a bad request if the body is not a JSON object with valid patch fields, if
/// both `body` and `appendBody` are present, or if either document fails body checks.
pub(crate) fn decode_journal_entry_patch(body: &[u8]) -> Result<JournalEntryPatch, AppError> {
    let (mut patch, (document, appended)): (JournalEntryPatch, (Option<Value>, Option<Value>)) =
        decode_object_with(body, |members| {
            (members.remove("body"), members.remove("appendBody"))
        })?;
    if document.is_some() && appended.is_some() {
        return Err(AppError::bad_request(
            "`body` and `appendBody` cannot be sent in the same patch",
        )
        .with_field("appendBody"));
    }
    patch.body = match document {
        None => BodyChange::Keep,
        Some(value) => BodyChange::parse(value).map_err(body_refused)?,
    };
    patch.append_body = match appended {
        None => None,
        Some(value) => {
            Body::parse(value).map_err(|error| AppError::from_body_error("appendBody", error))?
        }
    };
    Ok(patch)
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;
    use crate::error::ErrorKind;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Record {
        #[serde(default)]
        title: String,
    }

    #[test]
    fn whatever_is_wrong_with_a_body_is_a_bad_request() {
        for body in [
            "",
            "{",
            "nope",
            "null",
            "[]",
            r#"["x"]"#,
            "7",
            r#""text""#,
            r#"{"title": 7}"#,
        ] {
            let error = decode_object::<Record>(body.as_bytes()).expect_err("no record");
            assert_eq!(error.kind(), ErrorKind::BadRequest, "body {body:?}");
        }
        assert_eq!(
            decode_object::<Record>(br#"{"title": "x", "more": 1}"#).expect("a record"),
            Record {
                title: "x".to_owned()
            },
            "an object with the members is decoded"
        );
    }

    /// A record of two members that may not be left out.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Pair {
        a: u32,
        b: u32,
    }

    /// Checks that `body` is answered by [`decode_object`] as it is when decoded through
    /// a JSON tree.
    #[track_caller]
    fn check_answered_as_through_a_tree<T>(body: &[u8])
    where
        T: DeserializeOwned + PartialEq + fmt::Debug,
    {
        let straight = decode_object::<T>(body);
        let through = decode_object_with::<T, ()>(body, |_| ()).map(|(decoded, ())| decoded);
        let shown = String::from_utf8_lossy(body);
        match (&straight, &through) {
            (Ok(straight), Ok(through)) => assert_eq!(straight, through, "{shown}"),
            (Err(straight), Err(through)) => assert_eq!(
                (straight.kind(), straight.to_string()),
                (through.kind(), through.to_string()),
                "{shown}"
            ),
            _ => panic!("{shown}: {straight:?}, through a tree {through:?}"),
        }
    }

    /// Decoding a body straight into its record answers as decoding it through a JSON
    /// tree did, whatever is wrong with it: the same error for JSON that is broken
    /// anywhere (in a member the record ignores too: a lone surrogate, a byte that is no
    /// UTF-8, a number out of range), for JSON that is no object, and for the first
    /// member in the order of their names; and a member sent twice is taken at its last
    /// value.
    #[test]
    fn a_body_is_answered_as_through_a_json_tree() {
        let records: [&[u8]; 21] = [
            b"",
            b"{",
            b"nope",
            b"null",
            b"[]",
            b"[0, 0, 0]",
            br#"["x"]"#,
            b"7",
            br#""text""#,
            br#"{"title": 7}"#,
            br#"{"title": 7, "more": }"#,
            br#"{"title": "x"} x"#,
            br#"{"more": "\ud800", "title": "x"}"#,
            b"{\"more\": \"\xff\", \"title\": \"x\"}",
            b"{\"more\": \"\x01\"}",
            br#"{"more": 1e400}"#,
            br#"{"more": [1, {"a": [true, null, -2.5]}], "title": "x"}"#,
            br#"{"title": "x", "title": "y"}"#,
            br"{1: 2}",
            b" \t\r\n{\"title\": \"x\"}",
            b"{}",
        ];
        for body in records {
            check_answered_as_through_a_tree::<Record>(body);
        }
        for body in [
            br#"{"b": "x", "a": "y"}"#.as_slice(),
            br#"{"b": 1}"#,
            br#"{"a": 1, "b": 2, "a": 3}"#,
            br#"{"a": 1, "b": 2}"#,
        ] {
            check_answered_as_through_a_tree::<Pair>(body);
        }
        let pair: Pair = decode_object(br#"{"a": 1, "b": 2, "a": 3}"#).expect("a pair");
        assert_eq!(
            pair,
            Pair { a: 3, b: 2 },
            "the last value of a member sent twice"
        );
    }

    #[test]
    fn the_members_can_be_looked_at_before_decoding() {
        let (record, had_title): (Record, bool) =
            decode_object_with(br#"{"title": "x"}"#, |members| {
                members.contains_key("title")
            })
            .expect("a record");
        assert!(had_title, "what the preparation returns comes back");
        assert_eq!(record.title, "x");
    }
}

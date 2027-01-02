//! Attribute validation and compact JSON byte sizing for [`super::prefill_block_cache`].

use fvoci_model::action_button::is_valid_action_button_actions;
use fvoci_model::bookmark::is_bookmark_url;
use fvoci_model::is_id;
use serde_json::{Map, Value};
use yrs::Number;

use crate::schema::{AtFallback, Attribute, Fallback};

use super::spec::{AttrRule, AttrSpec};
use super::{FileCollector, int_json_len, json_str_len};

pub(super) enum AttrsCheck<'a> {
    Absent,
    Present(&'a Map<String, Value>),
    Invalid,
}

pub(super) fn check_attrs_match<'a>(
    attrs: Option<&'a Value>,
    specs: &[AttrSpec],
) -> AttrsCheck<'a> {
    let given = match attrs {
        None => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) => return AttrsCheck::Invalid,
    };
    if let Some(map) = given {
        for (name, val) in map {
            let Some(spec) = specs.iter().find(|spec| spec.name == name) else {
                return AttrsCheck::Invalid;
            };
            if !attr_rule_allows(spec.rule, val) {
                return AttrsCheck::Invalid;
            }
        }
    }
    for spec in specs {
        if spec.required && !given.is_some_and(|map| map.contains_key(spec.name)) {
            return AttrsCheck::Invalid;
        }
    }
    match given {
        None => AttrsCheck::Absent,
        Some(map) => AttrsCheck::Present(map),
    }
}

/// The attributes written for an element of `kind`, as how many there are and their
/// bytes with the commas between them; the `fileId` of an image or of a file is noted in
/// `files`. `None` only if a value is of a kind the stored form never holds
/// ([`AttrBytes::Unsupported`]: a number that is no whole `i64`, `null`, a list or an
/// object). An attribute left out ([`AttrBytes::Omitted`]) is not counted, and the answer
/// is still `Some`: one not given that has no fallback, and the three whose fallback is not
/// written ([`AtFallback::LeftOut`]: `colspan` and `rowspan` of a cell, `start` of an
/// ordered list), given as 1 or not given. Any other at its fallback is counted.
pub(super) fn count_element_attrs<'a>(
    kind: &str,
    schema_attrs: &[Attribute],
    given: Option<&'a Map<String, Value>>,
    files: &mut FileCollector<'a>,
) -> Option<(usize, usize)> {
    let mut count = 0_usize;
    let mut bytes = 0_usize;
    for &attr in schema_attrs {
        let val = given.and_then(|attrs| attrs.get(attr.name));
        match canonical_attr_bytes(kind, attr, val, files) {
            AttrBytes::Unsupported => return None,
            AttrBytes::Omitted => {}
            AttrBytes::Bytes(len) => {
                if count > 0 {
                    bytes += 1;
                }
                bytes += attr.name.len() + 3 + len;
                count += 1;
            }
        }
    }
    Some((count, bytes))
}

enum AttrBytes {
    Omitted,
    Bytes(usize),
    Unsupported,
}

fn canonical_attr_bytes<'a>(
    kind: &str,
    attr: Attribute,
    given: Option<&'a Value>,
    files: &mut FileCollector<'a>,
) -> AttrBytes {
    match given {
        None => match attr.fallback {
            Fallback::None => AttrBytes::Omitted,
            Fallback::Integer(number) => {
                if attr.at_fallback == AtFallback::LeftOut {
                    AttrBytes::Omitted
                } else {
                    AttrBytes::Bytes(int_json_len(number))
                }
            }
            Fallback::Boolean(truth) => {
                if attr.at_fallback == AtFallback::LeftOut {
                    AttrBytes::Omitted
                } else {
                    AttrBytes::Bytes(if truth { 4 } else { 5 })
                }
            }
            Fallback::Text(text) => {
                if attr.at_fallback == AtFallback::LeftOut {
                    AttrBytes::Omitted
                } else {
                    AttrBytes::Bytes(json_str_len(text))
                }
            }
        },
        Some(Value::Bool(truth)) => {
            if attr.at_fallback == AtFallback::LeftOut && attr.fallback == Fallback::Boolean(*truth)
            {
                return AttrBytes::Omitted;
            }
            AttrBytes::Bytes(if *truth { 4 } else { 5 })
        }
        Some(Value::Number(num)) => {
            let Some(whole) = num
                .as_i64()
                .or_else(|| match Number::try_i64(num.as_f64()?) {
                    Number::Int(n) => Some(n),
                    Number::Float(_) => None,
                })
            else {
                return AttrBytes::Unsupported;
            };
            if attr.at_fallback == AtFallback::LeftOut && attr.fallback == Fallback::Integer(whole)
            {
                return AttrBytes::Omitted;
            }
            AttrBytes::Bytes(int_json_len(whole))
        }
        Some(Value::String(text)) => {
            if matches!(kind, "image" | "file") && attr.name == "fileId" {
                files.push(text.as_str());
            }
            AttrBytes::Bytes(json_str_len(text))
        }
        Some(_) => AttrBytes::Unsupported,
    }
}

fn attr_rule_allows(rule: AttrRule, value: &Value) -> bool {
    match rule {
        AttrRule::Text(max) => value.as_str().is_some_and(|text| utf16_len(text) <= max),
        AttrRule::NonEmptyText(max) => value
            .as_str()
            .is_some_and(|text| (1..=max).contains(&utf16_len(text))),
        AttrRule::Integer(low, high) => value.as_f64().is_some_and(|number| {
            number.fract() == 0.0 && (f64::from(low)..=f64::from(high)).contains(&number)
        }),
        AttrRule::Boolean => value.is_boolean(),
        AttrRule::Language => value.as_str().is_some_and(is_language),
        AttrRule::Id => value.as_str().is_some_and(is_id),
        AttrRule::WebUrl => value.as_str().is_some_and(is_bookmark_url),
        AttrRule::OneOf(allowed) => value.as_str().is_some_and(|text| allowed.contains(&text)),
        AttrRule::ActionButtonActions => value.as_str().is_some_and(is_valid_action_button_actions),
    }
}

fn utf16_len(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.encode_utf16().count()
}

fn is_language(text: &str) -> bool {
    (1..=40).contains(&text.len())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '.' | '_' | '-'))
}

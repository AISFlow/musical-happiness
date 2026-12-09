//! Canonical mark validation and compact JSON byte sizing for [`super::prefill_block_cache`].

use fvoci_model::{inline_comment::is_suggestion_meta, is_allowed_href, is_id};
use serde_json::Value;

use crate::schema;

use super::{MARK_MEMBERS, PLAIN_MARK_SHELL_BYTES, json_str_len};

const ATTRS_MARK_SHELL_BYTES: usize = r#"{"attrs":{},"type":""}"#.len();

#[derive(Clone, PartialEq, Eq)]
pub(super) struct CanonicalMark<'a> {
    pub(super) rank: usize,
    pub(super) name: &'a str,
    /// Sorted `(key, string_value)` pairs matching `serde_json::Map` key order.
    pub(super) attrs: Vec<(&'a str, &'a str)>,
}

pub(super) fn extract_canonical_marks<'a>(
    given: Option<&'a Value>,
    out: &mut Vec<CanonicalMark<'a>>,
) -> Option<()> {
    out.clear();
    let Some(marks) = given else {
        return Some(());
    };
    let marks = marks.as_array()?;
    for mark in marks {
        let obj = mark.as_object()?;
        if obj
            .iter()
            .any(|(k, v)| !MARK_MEMBERS.contains(&k.as_str()) || v.is_null())
        {
            return None;
        }
        let name = obj.get("type")?.as_str()?;
        let rank = schema::mark_rank(name)?;
        if out.iter().any(|existing| existing.name == name) {
            return None;
        }
        let attrs = match obj.get("attrs") {
            None => None,
            Some(Value::Object(map)) => Some(map),
            Some(_) => return None,
        };
        let expected = schema::mark_attributes(name);
        let parsed = if expected.is_empty() {
            if attrs.is_some_and(|map| !map.is_empty()) {
                return None;
            }
            Vec::new()
        } else {
            let map = attrs?;
            if map.len() != expected.len() {
                return None;
            }
            let mut pairs = Vec::with_capacity(expected.len());
            for &key in expected {
                let val = map.get(key)?.as_str()?;
                if !mark_attr_allowed(name, key, val) {
                    return None;
                }
                pairs.push((key, val));
            }
            pairs
        };
        out.push(CanonicalMark {
            rank,
            name,
            attrs: parsed,
        });
    }
    out.sort_unstable_by(|a, b| (a.rank, a.name).cmp(&(b.rank, b.name)));
    Some(())
}

fn mark_attr_allowed(mark: &str, key: &str, val: &str) -> bool {
    match (mark, key) {
        ("link", "href") => is_allowed_href(val),
        ("inlineComment", "threadId") => is_id(val),
        ("suggestionInsert" | "suggestionDelete", "meta") => is_suggestion_meta(val),
        _ => false,
    }
}

pub(super) fn canonical_mark_bytes(mark: &CanonicalMark<'_>) -> usize {
    if mark.attrs.is_empty() {
        return PLAIN_MARK_SHELL_BYTES + mark.name.len();
    }
    let mut bytes = ATTRS_MARK_SHELL_BYTES + mark.name.len();
    for (idx, (key, val)) in mark.attrs.iter().enumerate() {
        if idx > 0 {
            bytes += 1;
        }
        bytes += key.len() + 3 + json_str_len(val);
    }
    bytes
}

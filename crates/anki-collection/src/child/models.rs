//! The note types and decks of a collection's `col` row, as Anki writes them in JSON:
//! at most [`MAX_MODELS`] of each, [`MAX_FIELDS`] fields and templates a type, and no
//! name holding U+0000. The nesting of the whole of each text, the values the reader
//! skips among it, is at most [`MAX_DEPTH`], looked at before it is parsed: `serde_json`
//! bounds the nesting of what it reads into a type, not of a value it skips (a key the
//! types here do not name), which it walks with a stack of its own as deep as the text.

use std::collections::HashMap;

use serde::Deserialize;

use crate::collection::{NoteType, Template};
use crate::wire::{MAX_FIELDS, MAX_MODELS};

#[derive(Deserialize)]
struct ModelJson {
    #[serde(rename = "type", default)]
    kind: i64,
    #[serde(default)]
    flds: Vec<OrderedName>,
    #[serde(default)]
    tmpls: Vec<TemplateJson>,
}

#[derive(Deserialize)]
struct OrderedName {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ord: i64,
}

#[derive(Deserialize)]
struct TemplateJson {
    #[serde(default)]
    qfmt: String,
    #[serde(default)]
    afmt: String,
    #[serde(default)]
    ord: i64,
}

#[derive(Deserialize)]
struct DeckJson {
    #[serde(default)]
    name: String,
}

/// The deepest JSON of `col` read: Anki's own is four deep, and `serde_json` refuses
/// more than 128 in what it reads.
const MAX_DEPTH: usize = 128;

fn parse_json<T: for<'de> Deserialize<'de>>(text: &str, what: &str) -> Result<T, String> {
    shallow(text).map_err(|depth| format!("{what}: nested deeper than {depth}"))?;
    serde_json::from_str(text).map_err(|error| format!("{what}: {error}"))
}

/// Whether no array or object of `text` lies deeper than [`MAX_DEPTH`], read once as
/// JSON's tokens: a bracket within a string is none. Text that is not JSON is left to
/// the parser to refuse.
fn shallow(text: &str) -> Result<(), usize> {
    let (mut depth, mut in_string, mut escaped) = (0_usize, false, false);
    for byte in text.bytes() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'[' | b'{' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(MAX_DEPTH);
                }
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// Refuses a string holding U+0000, which no column of the server's may hold.
fn no_nul<'text>(what: &str, mut texts: impl Iterator<Item = &'text str>) -> Result<(), String> {
    if texts.any(|text| text.contains('\0')) {
        return Err(format!("{what}: a name holds U+0000"));
    }
    Ok(())
}

/// The note types of `col.models`, by identifier, at most [`MAX_MODELS`]: why not, if
/// it is not JSON of note types.
pub(super) fn note_types(models: &str) -> Result<HashMap<i64, NoteType>, String> {
    let parsed: HashMap<String, ModelJson> = parse_json(models, "the note types")?;
    let mut out = HashMap::new();
    for (id, mut model) in parsed.into_iter().take(MAX_MODELS) {
        let Ok(id) = id.parse::<i64>() else {
            continue;
        };
        model.flds.sort_by_key(|field| field.ord);
        model.tmpls.sort_by_key(|template| template.ord);
        let fields: Vec<String> = model
            .flds
            .into_iter()
            .take(MAX_FIELDS)
            .map(|f| f.name)
            .collect();
        // Each template read once, here, under the child's limits: a card is put
        // together from the places of its fields.
        let templates = model
            .tmpls
            .iter()
            .take(MAX_FIELDS)
            .map(|t| Template::of(&t.qfmt, &t.afmt, &fields))
            .collect();
        out.insert(
            id,
            NoteType {
                cloze: model.kind == 1,
                fields,
                templates,
            },
        );
    }
    no_nul(
        "the note types",
        out.values()
            .flat_map(|kind| kind.fields.iter().map(String::as_str)),
    )?;
    Ok(out)
}

/// The decks of `col.decks`, by identifier: their names; why not, if it is not JSON of
/// decks.
pub(super) fn decks_of(decks: &str) -> Result<HashMap<i64, String>, String> {
    let parsed: HashMap<String, DeckJson> = parse_json(decks, "the decks")?;
    let decks: HashMap<i64, String> = parsed
        .into_iter()
        .take(MAX_MODELS)
        .filter_map(|(id, deck)| Some((id.parse().ok()?, deck.name)))
        .collect();
    no_nul("the decks", decks.values().map(String::as_str))?;
    Ok(decks)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note type whose key `extra`, which no type here names, holds `depth` arrays.
    fn nested(depth: usize) -> String {
        format!(
            r#"{{"1": {{"type": 0, "flds": [{{"name": "Front", "ord": 0}}], "tmpls": [],
                "extra": {}{}}}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        )
    }

    /// The child reads at most 1,000 note types of `col.models`, and hands over no more.
    #[test]
    fn note_types_past_the_most_a_collection_may_have_are_not_read() {
        let types: Vec<String> = (1..=1_001)
            .map(|id| format!(r#""{id}": {{"type": 0}}"#))
            .collect();
        let read = note_types(&format!("{{{}}}", types.join(","))).expect("note types");
        assert_eq!(read.len(), 1_000);
    }

    #[test]
    fn the_nesting_of_what_the_reader_skips_is_bounded_as_well() {
        // R3: a value no type names is skipped with a stack of serde_json's own, as deep
        // as the text; `col` may hold 8 MiB of brackets.
        let error = note_types(&nested(100_000)).expect_err("too deep");
        assert!(error.contains("nested deeper than 128"), "{error}");
        let error = decks_of(&format!(
            r#"{{"1": {{"name": "x", "e": {}}}}}"#,
            "{".repeat(200)
        ))
        .expect_err("too deep");
        assert!(error.contains("nested deeper than 128"), "{error}");
        // As deep as the limit, it is read; brackets in a string are text.
        let kinds = note_types(&nested(MAX_DEPTH - 2)).expect("read");
        assert_eq!(kinds[&1].fields, ["Front"]);
        let deck = format!(r#"{{"1": {{"name": "{}\"]"}}}}"#, "[".repeat(1_000));
        assert!(decks_of(&deck).expect("read")[&1].ends_with("\"]"));
    }
}

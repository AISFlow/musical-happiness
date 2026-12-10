//! The note types and decks of a collection's `col` row, as Anki writes them in JSON:
//! at most [`MAX_MODELS`] of each, [`MAX_FIELDS`] fields and templates a type, and no
//! string holding U+0000. `serde_json` holds the nesting to its own limit of 128.

use std::collections::HashMap;

use serde::Deserialize;

use crate::collection::NoteType;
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

fn parse_json<T: for<'de> Deserialize<'de>>(text: &str, what: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|error| format!("{what}: {error}"))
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
        out.insert(
            id,
            NoteType {
                cloze: model.kind == 1,
                fields: model
                    .flds
                    .into_iter()
                    .take(MAX_FIELDS)
                    .map(|f| f.name)
                    .collect(),
                templates: model
                    .tmpls
                    .into_iter()
                    .take(MAX_FIELDS)
                    .map(|t| (t.qfmt, t.afmt))
                    .collect(),
            },
        );
    }
    no_nul(
        "the note types",
        out.values().flat_map(|kind| {
            kind.fields.iter().map(String::as_str).chain(
                kind.templates
                    .iter()
                    .flat_map(|(question, answer)| [question.as_str(), answer.as_str()]),
            )
        }),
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

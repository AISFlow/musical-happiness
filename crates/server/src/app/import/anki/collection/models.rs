//! The note types and decks of a collection's `col` row, as Anki writes them in JSON.

use std::collections::HashMap;

use serde::Deserialize;

use super::{CollectionError, MAX_FIELDS, NoteType};

/// The most note types and decks a collection may have.
const MAX_MODELS: usize = 1_000;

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

fn parse_json<T: for<'de> Deserialize<'de>>(text: &str, what: &str) -> Result<T, CollectionError> {
    crate::app::import::bundle::check_json_safety(text.as_bytes(), 16)
        .map_err(|error| CollectionError::NotAnki(format!("{what}: {error}")))?;
    serde_json::from_str(text).map_err(|error| CollectionError::NotAnki(format!("{what}: {error}")))
}

/// The note types of `col.models`, by identifier, at most [`MAX_MODELS`].
pub(super) fn note_types(models: &str) -> Result<HashMap<i64, NoteType>, CollectionError> {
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
    Ok(out)
}

/// The decks of `col.decks`, by identifier: their names.
pub(super) fn decks_of(decks: &str) -> Result<HashMap<i64, String>, CollectionError> {
    let parsed: HashMap<String, DeckJson> = parse_json(decks, "the decks")?;
    Ok(parsed
        .into_iter()
        .take(MAX_MODELS)
        .filter_map(|(id, deck)| Some((id.parse().ok()?, deck.name)))
        .collect())
}

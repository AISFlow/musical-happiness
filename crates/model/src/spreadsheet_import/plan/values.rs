//! A cell as the value of its property: the labels a cell of choices names, the options
//! an import adds for them, and the value read by the type the property has.

use std::collections::HashMap;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization as _;

use super::super::cells::{choices_of, is_email_address, parse_checkbox, parse_day, parse_number};
use super::super::{
    SPREADSHEET_MAX_CHOICES_PER_CELL, SPREADSHEET_MAX_NEW_OPTIONS, SpreadsheetWarning,
    SpreadsheetWarningCode, SpreadsheetWarnings,
};
use crate::JsonMap;
use crate::card_property::{CardPropertyDefinition, PropertyColor, PropertyOption, PropertyType};
use crate::id::new_id;

/// The colors options an import adds are given, in turn.
const OPTION_COLORS: [PropertyColor; 9] = [
    PropertyColor::Blue,
    PropertyColor::Green,
    PropertyColor::Orange,
    PropertyColor::Purple,
    PropertyColor::Yellow,
    PropertyColor::Pink,
    PropertyColor::Gray,
    PropertyColor::Brown,
    PropertyColor::Red,
];

/// The most characters of an option's label an import makes; a longer label is cut.
const MAX_OPTION_LABEL_CHARS: usize = 200;

/// The labels a cell names of a property of choices; none for another type.
pub(super) fn labels_of(property_type: PropertyType, cell: &str) -> Vec<String> {
    let cell = cell.trim();
    match property_type {
        PropertyType::Select if !cell.is_empty() => vec![option_label(cell)],
        PropertyType::MultiSelect => choices_of(cell)
            .take(SPREADSHEET_MAX_CHOICES_PER_CELL)
            .map(option_label)
            .collect(),
        _ => Vec::new(),
    }
}

/// A label as an option is made of it: in NFC, cut to [`MAX_OPTION_LABEL_CHARS`], without
/// white space around it after the cut too, so that a label made of a label is itself.
fn option_label(label: &str) -> String {
    let cut: String = label.trim().nfc().take(MAX_OPTION_LABEL_CHARS).collect();
    cut.trim_end().to_owned()
}

/// Warns of a cell of choices the import does not take whole, at `(row, column)`: one
/// with more choices than a cell keeps, the rest left out, and one with a choice longer
/// than an option's label, cut (two choices alike up to the cut are one option).
pub(super) fn choice_warnings(
    property_type: PropertyType,
    cell: &str,
    (row, column): (u32, Option<u32>),
    warnings: &mut SpreadsheetWarnings,
) {
    let (choices, total): (Vec<&str>, usize) = match property_type {
        PropertyType::Select => (vec![cell.trim()], 1),
        PropertyType::MultiSelect => (
            choices_of(cell)
                .take(SPREADSHEET_MAX_CHOICES_PER_CELL)
                .collect(),
            choices_of(cell).count(),
        ),
        _ => return,
    };
    if let Some(past) = total.checked_sub(SPREADSHEET_MAX_CHOICES_PER_CELL)
        && past > 0
    {
        let dropped = SpreadsheetWarning::new(SpreadsheetWarningCode::ChoicesDropped);
        let dropped = dropped.at_row(row).at_column(column).counting(past);
        warnings.push(dropped.limited(SPREADSHEET_MAX_CHOICES_PER_CELL));
    }
    let long = choices
        .iter()
        .take(SPREADSHEET_MAX_CHOICES_PER_CELL)
        .any(|choice| choice.nfc().count() > MAX_OPTION_LABEL_CHARS);
    if long {
        let cut = SpreadsheetWarning::new(SpreadsheetWarningCode::ChoiceCut).at_row(row);
        warnings.push(cut.at_column(column).limited(MAX_OPTION_LABEL_CHARS));
    }
}

/// A label as options are matched by: in NFC, in lowercase, without white space around.
fn option_key(label: &str) -> String {
    option_label(label).to_lowercase()
}

/// The options of the properties of choices, by their labels, as the import adds them.
#[derive(Debug, Default)]
pub(super) struct Options {
    /// For each property (by its place among the definitions), its options' identifiers
    /// by their keys ([`option_key`]).
    by_key: HashMap<usize, HashMap<String, String>>,
    /// How many options the import added to each property.
    added: HashMap<usize, usize>,
}

impl Options {
    pub(super) fn of(definitions: &[CardPropertyDefinition]) -> Self {
        let by_key = definitions
            .iter()
            .enumerate()
            .map(|(index, definition)| {
                let mut keys = HashMap::new();
                for option in &definition.options {
                    keys.entry(option_key(&option.label))
                        .or_insert_with(|| option.id.clone());
                }
                (index, keys)
            })
            .collect();
        Self {
            by_key,
            added: HashMap::new(),
        }
    }

    /// Adds `label` to the property at `index` unless it has it, or has as many new
    /// options as an import adds.
    pub(super) fn add(
        &mut self,
        index: usize,
        definition: &mut CardPropertyDefinition,
        label: &str,
    ) {
        let keys = self.by_key.entry(index).or_default();
        let key = option_key(label);
        if key.is_empty() || keys.contains_key(&key) {
            return;
        }
        let added = self.added.entry(index).or_default();
        if *added >= SPREADSHEET_MAX_NEW_OPTIONS {
            return;
        }
        let color = OPTION_COLORS[definition.options.len() % OPTION_COLORS.len()];
        let option = PropertyOption::new(new_id(), label, color);
        keys.insert(key, option.id.clone());
        definition.options.push(option);
        *added += 1;
    }

    pub(super) fn keys(&self, index: usize) -> Option<&HashMap<String, String>> {
        self.by_key.get(&index)
    }
}

/// The value a property of `definition` takes of a cell's text, or why it takes none.
pub(super) fn value_of(
    definition: &CardPropertyDefinition,
    cell: &str,
    options: Option<&HashMap<String, String>>,
) -> Result<Value, SpreadsheetWarningCode> {
    let dropped = SpreadsheetWarningCode::ValueMismatch;
    let option_id = |label: &str| options.and_then(|keys| keys.get(&option_key(label)).cloned());
    match definition.property_type {
        PropertyType::Number => parse_number(cell).map(Value::String).ok_or(dropped),
        PropertyType::Date => {
            let day = parse_day(cell).ok_or(dropped)?;
            let mut date = JsonMap::new();
            date.insert("from".to_owned(), Value::String(day));
            Ok(date.into())
        }
        PropertyType::Checkbox => parse_checkbox(cell)
            .map(|checked| Value::String(checked.to_string()))
            .ok_or(dropped),
        PropertyType::Url => {
            let address = cell.trim();
            let fits = !address.chars().any(char::is_whitespace)
                && address.chars().any(char::is_alphanumeric);
            fits.then(|| Value::String(address.to_owned()))
                .ok_or(dropped)
        }
        PropertyType::Email => is_email_address(cell)
            .then(|| Value::String(cell.trim().to_owned()))
            .ok_or(dropped),
        PropertyType::Select => option_id(cell)
            .map(Value::String)
            .ok_or(SpreadsheetWarningCode::OptionLimit),
        PropertyType::MultiSelect => {
            let labels = labels_of(PropertyType::MultiSelect, cell);
            let mut ids: Vec<Value> = Vec::with_capacity(labels.len());
            for label in &labels {
                let id = option_id(label).ok_or(SpreadsheetWarningCode::OptionLimit)?;
                if !ids.iter().any(|seen| seen.as_str() == Some(id.as_str())) {
                    ids.push(Value::String(id));
                }
            }
            if ids.is_empty() {
                return Err(dropped);
            }
            Ok(Value::Array(ids))
        }
        _ => Ok(Value::String(cell.to_owned())),
    }
}

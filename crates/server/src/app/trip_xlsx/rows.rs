//! What the sheets' readers share: the warnings of an import, bounded, and finding a
//! column by its header and a cell's text as it was before the export escaped it.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    Refusals, TripList, TripNoteSeed, TripSectionKind, TripSettings, TripSettingsUpdate, ellipsized,
};

use super::ooxml::{ParsedSheet, XlsxCell};
use super::writer;

/// How many characters of a workbook sheet's name an import warning shows.
const SHEET_NAME_CHARS: usize = 64;

/// A workbook sheet's name shortened for an import warning.
pub(super) fn shown_sheet(name: &str) -> String {
    ellipsized(name, SHEET_NAME_CHARS)
}

/// The most warnings an import answers with; past them it says how many more there were.
pub(super) const MAX_WARNINGS: usize = 50;

/// The warnings of an import, bounded by [`MAX_WARNINGS`].
#[derive(Debug, Default)]
pub(super) struct Warnings {
    list: Vec<String>,
    more: usize,
    full: HashSet<TripList>,
}

impl Warnings {
    pub(super) fn push(&mut self, warning: String) {
        if self.list.len() < MAX_WARNINGS {
            self.list.push(warning);
        } else {
            self.more = self.more.saturating_add(1);
        }
    }

    /// Whether row `index` (from 0) of `sheet` goes into `list`, which holds `held`
    /// rows already: a row the create's check refuses is skipped with a warning, and so
    /// is every row once the list holds as many as a trip may, with one warning a list.
    pub(super) fn admit(
        &mut self,
        sheet: &ParsedSheet,
        index: usize,
        list: TripList,
        held: usize,
        checked: Result<(), Refusals>,
    ) -> bool {
        if held >= list.max_rows() {
            if self.full.insert(list) {
                self.push(format!(
                    "{}: only the first {} rows are imported",
                    list.as_str(),
                    list.max_rows()
                ));
            }
            return false;
        }
        if let Err(refused) = checked {
            self.push(format!(
                "{} row {}: skipped ({refused})",
                shown_sheet(&sheet.name),
                index + 1
            ));
            return false;
        }
        true
    }

    pub(super) fn finish(mut self) -> Vec<String> {
        if self.more > 0 {
            self.list.push(format!("…and {} more warnings", self.more));
        }
        self.list
    }
}

pub(super) fn matches_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

/// Whether `raw` is empty or a human placeholder (`-`, `—`, `–`, `N/A`, `해당없음`)
/// meaning "left blank" in a structured cell.
pub(super) fn is_blank_placeholder(raw: &str) -> bool {
    let trimmed = raw.trim();
    matches!(trimmed, "" | "-" | "—" | "–" | "해당없음" | "해당 없음")
        || trimmed.eq_ignore_ascii_case("n/a")
}

/// Whether every cell in `row` is empty or a blank placeholder.
pub(super) fn is_blank_row(row: &[XlsxCell]) -> bool {
    row.iter()
        .all(|cell| is_blank_placeholder(writer::unescape_formula(&cell.text)))
}

pub(super) fn header_map(row: &[XlsxCell]) -> HashMap<String, usize> {
    row.iter()
        .enumerate()
        .filter(|(_, c)| !c.text.is_empty())
        .map(|(i, c)| (writer::unescape_formula(c.text.trim()).to_lowercase(), i))
        .collect()
}

pub(super) fn find_col(headers: &HashMap<String, usize>, aliases: &[&str]) -> Option<usize> {
    aliases
        .iter()
        .find_map(|alias| headers.get(*alias).copied())
        .or_else(|| {
            aliases.iter().find_map(|alias| {
                headers
                    .iter()
                    .filter(|(key, _)| key.contains(alias))
                    .map(|(_, &idx)| idx)
                    .min()
            })
        })
}

pub(super) fn cell_at(row: &[XlsxCell], idx: Option<usize>) -> Option<&XlsxCell> {
    idx.and_then(|i| row.get(i))
}

/// The text of a cell as it was before the export escaped it.
pub(super) fn text_at(row: &[XlsxCell], idx: Option<usize>) -> String {
    cell_at(row, idx).map_or_else(String::new, |c| {
        writer::unescape_formula(&c.text).to_owned()
    })
}

/// Which missing trip date bounds may be inferred from Day notes.
#[derive(Debug, Clone, Copy)]
pub(super) struct InferBounds {
    pub(super) start: bool,
    pub(super) end: bool,
}

/// The trip's dates, where the money sheet gives none, from the days of its notes,
/// never producing an inverted range (`end_date < start_date`).
pub(super) fn infer_dates(
    settings: &mut TripSettings,
    notes: &[TripNoteSeed],
    bounds: InferBounds,
) {
    let days = notes
        .iter()
        .filter(|note| note.section_kind == TripSectionKind::Day)
        .filter_map(|note| note.day_date.as_deref());
    let (first, last) = days.fold(
        (None, None),
        |(min, max): (Option<&str>, Option<&str>), day| {
            (
                Some(min.map_or(day, |min| min.min(day))),
                Some(max.map_or(day, |max| max.max(day))),
            )
        },
    );
    if bounds.start
        && settings.start_date.is_none()
        && let Some(first) = first
        && settings.end_date.as_deref().is_none_or(|end| first <= end)
    {
        settings.start_date = Some(first.to_owned());
    }
    if bounds.end
        && settings.end_date.is_none()
        && let Some(last) = last
        && settings
            .start_date
            .as_deref()
            .is_none_or(|start| last >= start)
    {
        settings.end_date = Some(last.to_owned());
    }
}

/// What a workbook says of a trip's dates where its money sheet says none ([`InferBounds`]):
/// the days of its notes, as [`infer_dates`] reads them, next to the dates it does say.
pub(super) fn infer_update_dates(
    update: &mut TripSettingsUpdate,
    notes: &[TripNoteSeed],
    bounds: InferBounds,
) {
    let mut said = TripSettings {
        start_date: update.start_date.clone().flatten(),
        end_date: update.end_date.clone().flatten(),
        ..TripSettings::default()
    };
    infer_dates(&mut said, notes, bounds);
    if update.start_date.is_none() {
        update.start_date = said.start_date.map(Some);
    }
    if update.end_date.is_none() {
        update.end_date = said.end_date.map(Some);
    }
}

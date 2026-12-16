//! The settings rows at the top of the sheet of money (`2_경비_정산`): a label and its
//! value each, read into what the workbook says of the trip's title, dates, currencies,
//! exchange rates and budget. A row a sheet leaves out says nothing; a row left blank
//! clears what it names.

use std::collections::BTreeMap;

use fvoci_model::{TRIP_MAX_TITLE_CHARS, TripSettingsUpdate};

use super::money_rows::{SHEET_NAME, SheetMoney};
use super::money_values::{currency_code, parse_minor};
use super::ooxml::{XlsxCell, parse_cell_date};
use super::{Warnings, is_blank_placeholder, matches_any};

/// The settings rows read so far, checked when the sheet ends.
#[derive(Default)]
pub(super) struct SettingsRows {
    update: TripSettingsUpdate,
    rates: BTreeMap<String, f64>,
    saw_rates: bool,
    budget: Option<String>,
}

pub(super) fn read_setting(
    row: &[XlsxCell],
    rows: &mut SettingsRows,
    out: &mut SheetMoney,
    w: &mut Warnings,
) {
    let Some(key) = row.first() else {
        return;
    };
    let key = key.text.trim().to_lowercase();
    let value = row.get(1);
    let text = value.map_or("", |cell| super::writer::unescape_formula(cell.text.trim()));
    let blank = is_blank_placeholder(text);
    let update = &mut rows.update;
    if matches_any(&key, &["여행 이름", "여행명", "제목", "title", "trip name"]) {
        if text.chars().count() > TRIP_MAX_TITLE_CHARS {
            w.push(format!(
                "{SHEET_NAME}: the title is longer than {TRIP_MAX_TITLE_CHARS} characters"
            ));
        } else if !text.is_empty() {
            out.title = Some(text.to_owned());
        }
    } else if matches_any(&key, &["예산", "budget"]) {
        rows.budget = (!blank).then(|| text.to_owned());
        if blank {
            update.budget_home_minor = Some(None);
        }
    } else if matches_any(&key, &["시작", "출발", "start"]) {
        out.explicit_start = true;
        update.start_date = if blank {
            Some(None)
        } else {
            read_date_cell("start", value, text, w).map(Some)
        };
    } else if matches_any(&key, &["종료", "귀국", "end"]) {
        out.explicit_end = true;
        update.end_date = if blank {
            Some(None)
        } else {
            read_date_cell("end", value, text, w).map(Some)
        };
    } else if matches_any(&key, &["기준 통화", "기준통화", "home"]) {
        update.home_currency = (!blank).then(|| currency_code(text)).flatten();
    } else if matches_any(
        &key,
        &[
            "여행 통화",
            "현지 통화",
            "현지통화",
            "trip currency",
            "default",
        ],
    ) {
        update.default_trip_currency = (!blank).then(|| currency_code(text)).flatten();
    } else if matches_any(&key, &["환율", "rate"]) {
        rows.saw_rates = true;
        if blank {
            rows.rates.clear();
        } else {
            for pair in text.split([';', ',']) {
                if let Some((code, number)) = pair.split_once(['=', ':'])
                    && let Some(code) = currency_code(code)
                    && let Ok(rate) = number.trim().parse::<f64>()
                    && rate.is_finite()
                    && rate > 0.0
                {
                    rows.rates.insert(code, rate);
                }
            }
        }
    }
}

fn read_date_cell(
    label: &str,
    value: Option<&XlsxCell>,
    text: &str,
    w: &mut Warnings,
) -> Option<String> {
    if let Some(date) = value.and_then(parse_cell_date) {
        return Some(date);
    }
    w.push(format!("{SHEET_NAME}: invalid {label} date {text:?}"));
    None
}

/// Checks the settings rows read and writes them over `out.settings`, the trip's
/// defaults, keeping what they say as `out.update` for a trip written over: a sheet whose
/// settings are refused says none.
pub(super) fn finish_settings(rows: SettingsRows, out: &mut SheetMoney, w: &mut Warnings) {
    let mut update = rows.update;
    update.exchange_rates = (rows.saw_rates || !rows.rates.is_empty()).then_some(rows.rates);
    let home = update
        .home_currency
        .clone()
        .unwrap_or_else(|| out.settings.home_currency.clone());
    if let Some(raw) = rows.budget {
        match parse_minor(&raw, &home) {
            Some(minor) => {
                update.budget_home_minor = Some(Some(minor));
                // An amount of the currency it was read in: written over a trip, the two
                // go together, whatever the trip's currency is by then.
                update.home_currency = Some(home);
            }
            None => w.push(format!("{SHEET_NAME}: the budget {raw:?} is no amount")),
        }
    }
    if let Err(refused) = update.validate() {
        w.push(format!("{SHEET_NAME}: settings skipped ({refused})"));
        return;
    }
    let settings = &mut out.settings;
    let next_start = match update.start_date.as_ref().map(Option::as_deref) {
        None => settings.start_date.clone(),
        Some(None | Some("")) => None,
        Some(Some(d)) => Some(d.to_owned()),
    };
    let next_end = match update.end_date.as_ref().map(Option::as_deref) {
        None => settings.end_date.clone(),
        Some(None | Some("")) => None,
        Some(Some(d)) => Some(d.to_owned()),
    };
    if let (Some(start), Some(end)) = (&next_start, &next_end)
        && end < start
    {
        w.push(format!(
            "{SHEET_NAME}: settings skipped (endDate must be on or after startDate)"
        ));
        return;
    }
    settings.start_date = next_start;
    settings.end_date = next_end;
    if let Some(home) = &update.home_currency {
        settings.home_currency.clone_from(home);
    }
    if let Some(trip) = &update.default_trip_currency {
        settings.default_trip_currency.clone_from(trip);
    }
    if let Some(rates) = &update.exchange_rates {
        settings.exchange_rates.clone_from(rates);
    }
    if let Some(budget) = update.budget_home_minor {
        settings.budget_home_minor = budget;
    }
    out.update = update;
}

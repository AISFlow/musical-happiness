//! The sheet of money (`2_경비_정산`): the trip's settings as label and value rows, its
//! travelers under a `동행자` header, and its expenses under the header of their table
//! (`날짜 | 내역 | 분류 | 결제자 | 금액 | 통화 | 분담 방식 | 분담 상세 | 메모`). Amounts are
//! written in major units of their currency, exactly; a payer and the travelers an
//! expense is split between are named by name.

use std::collections::{BTreeMap, HashMap};

use fvoci_model::{
    NewTripExpense, NewTripTraveler, TRIP_MAX_TITLE_CHARS, TripExpense, TripExpenseSplit,
    TripExpenseSplitMode, TripList, TripSettings, TripSettingsUpdate, TripTraveler, new_id,
};

use super::money_values::{
    category_label, category_of, currency_code, expense_currency, format_minor, parse_minor,
    split_mode_label, split_mode_of, splits_of, traveler_export_labels, traveler_named,
};
use super::ooxml::{ParsedSheet, XlsxCell, parse_cell_date};
use super::writer::Cell;
use super::{Warnings, cell_at, find_col, header_map, matches_any, text_at};

/// The sheet's name.
pub(super) const SHEET_NAME: &str = "2_경비_정산";

/// The header of the expenses' table.
pub(super) const EXPENSE_HEADER: [&str; 9] = [
    "날짜",
    "내역",
    "분류",
    "결제자",
    "금액",
    "통화",
    "분담 방식",
    "분담 상세",
    "메모",
];

/// The header of the travelers' block.
const TRAVELER_HEADER: [&str; 4] = ["동행자", "역할", "합류일", "종료일"];

/// What the sheet gives.
#[derive(Debug, Default)]
pub(super) struct SheetMoney {
    pub(super) title: Option<String>,
    pub(super) settings: TripSettings,
    pub(super) travelers: Vec<TripTraveler>,
    pub(super) expenses: Vec<TripExpense>,
    /// Whether the sheet explicitly carried a `시작일` / `종료일` row (even if blank).
    pub(super) explicit_start: bool,
    pub(super) explicit_end: bool,
    /// The date of the last expense read: a row without one is of the same day.
    last_date: Option<String>,
}

impl SheetMoney {
    /// What a workbook without the sheet gives: the trip's `settings` alone.
    pub(super) fn of_settings(settings: TripSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }
}

/// What a row of the sheet is, by its cells.
enum RowKind {
    TravelerHeader,
    ExpenseHeader,
    Other,
}

fn row_kind(row: &[XlsxCell]) -> RowKind {
    let first = row
        .first()
        .map_or_default(|cell| cell.text.trim().to_lowercase());
    if matches!(
        first.as_str(),
        "동행자" | "travelers" | "traveler" | "이름" | "name"
    ) {
        return RowKind::TravelerHeader;
    }
    let h = header_map(row);
    let named = |aliases: &[&str]| aliases.iter().any(|alias| h.contains_key(*alias));
    if named(&["날짜", "date"]) && named(&["금액", "amount"]) {
        return RowKind::ExpenseHeader;
    }
    RowKind::Other
}

/// The settings rows read so far, checked when the sheet ends.
#[derive(Default)]
struct SettingsRows {
    update: TripSettingsUpdate,
    rates: BTreeMap<String, f64>,
    saw_rates: bool,
    budget: Option<String>,
}

fn read_setting(row: &[XlsxCell], rows: &mut SettingsRows, out: &mut SheetMoney, w: &mut Warnings) {
    let Some(key) = row.first() else {
        return;
    };
    let key = key.text.trim().to_lowercase();
    let value = row.get(1);
    let text = value.map_or("", |cell| super::writer::unescape_formula(cell.text.trim()));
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
        rows.budget = (!text.is_empty()).then(|| text.to_owned());
        if text.is_empty() {
            update.budget_home_minor = Some(None);
        }
    } else if matches_any(&key, &["시작", "출발", "start"]) {
        out.explicit_start = true;
        update.start_date = if text.is_empty() {
            Some(None)
        } else {
            read_date_cell("start", value, text, w).map(Some)
        };
    } else if matches_any(&key, &["종료", "귀국", "end"]) {
        out.explicit_end = true;
        update.end_date = if text.is_empty() {
            Some(None)
        } else {
            read_date_cell("end", value, text, w).map(Some)
        };
    } else if matches_any(&key, &["기준 통화", "기준통화", "home"]) {
        update.home_currency = currency_code(text);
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
        update.default_trip_currency = currency_code(text);
    } else if matches_any(&key, &["환율", "rate"]) {
        rows.saw_rates = true;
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

fn finish_settings(rows: SettingsRows, out: &mut SheetMoney, w: &mut Warnings) {
    let mut update = rows.update;
    update.exchange_rates = (rows.saw_rates || !rows.rates.is_empty()).then_some(rows.rates);
    let home = update
        .home_currency
        .clone()
        .unwrap_or_else(|| out.settings.home_currency.clone());
    if let Some(raw) = rows.budget {
        match parse_minor(&raw, &home) {
            Some(minor) => update.budget_home_minor = Some(Some(minor)),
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
    if let Some(home) = update.home_currency {
        settings.home_currency = home;
    }
    if let Some(trip) = update.default_trip_currency {
        settings.default_trip_currency = trip;
    }
    if let Some(rates) = update.exchange_rates {
        settings.exchange_rates = rates;
    }
    if let Some(budget) = update.budget_home_minor {
        settings.budget_home_minor = budget;
    }
}

fn read_traveler(
    sheet: &ParsedSheet,
    index: usize,
    row: &[XlsxCell],
    h: &HashMap<String, usize>,
    out: &mut SheetMoney,
    w: &mut Warnings,
) {
    let name = text_at(row, Some(0));
    if name.trim().is_empty() {
        return;
    }
    let input = NewTripTraveler {
        name: name.trim().to_owned(),
        sort_order: i32::try_from(out.travelers.len() + 1).unwrap_or(i32::MAX),
        user_id: None,
        role: text_at(row, find_col(h, &["역할", "role"])),
        active_from: cell_at(row, find_col(h, &["합류", "from"])).and_then(parse_cell_date),
        active_until: cell_at(row, find_col(h, &["종료", "until"])).and_then(parse_cell_date),
    };
    if w.admit(
        sheet,
        index,
        TripList::Travelers,
        out.travelers.len(),
        input.validate(),
    ) {
        out.travelers.push(TripTraveler {
            id: new_id(),
            sort_order: input.sort_order,
            name: input.name,
            role: input.role,
            active_from: input.active_from,
            active_until: input.active_until,
            ..TripTraveler::default()
        });
    }
}

fn read_expense(
    sheet: &ParsedSheet,
    index: usize,
    row: &[XlsxCell],
    h: &HashMap<String, usize>,
    out: &mut SheetMoney,
    w: &mut Warnings,
) {
    let col = |aliases: &[&str]| find_col(h, aliases);
    let title = text_at(row, col(&["내역", "항목", "title", "item"]));
    if title.trim().is_empty() {
        return;
    }
    let row_number = index + 1;
    let currency = expense_currency(
        SHEET_NAME,
        &text_at(row, col(&["통화", "currency"])),
        &out.settings.default_trip_currency,
        row_number,
        w,
    );
    let Some(amount_minor) = parse_minor(&text_at(row, col(&["금액", "amount"])), &currency)
    else {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: skipped (no amount)"
        ));
        return;
    };
    let written = cell_at(row, col(&["날짜", "date"])).and_then(parse_cell_date);
    let Some(expense_date) = written
        .or_else(|| out.last_date.clone())
        .or_else(|| out.settings.start_date.clone())
    else {
        w.push(format!("{SHEET_NAME} row {row_number}: skipped (no date)"));
        return;
    };
    out.last_date = Some(expense_date.clone());
    let payer = text_at(row, col(&["결제자", "payer", "paid"]));
    let paid_by = traveler_named(&out.travelers, &payer).map(|traveler| traveler.id.clone());
    if paid_by.is_none() && !payer.trim().is_empty() {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: no traveler {:?} paid",
            payer.trim()
        ));
    }
    let split_mode = split_mode_of(&text_at(row, col(&["분담 방식", "split mode", "split"])));
    let detail = text_at(row, col(&["분담 상세", "split detail", "shares"]));
    let splits = match splits_of(&detail, split_mode, &currency, &out.travelers) {
        Ok(splits) => splits,
        Err(why) => {
            w.push(format!("{SHEET_NAME} row {row_number}: skipped ({why})"));
            return;
        }
    };
    let input = NewTripExpense {
        expense_date,
        category: category_of(&text_at(row, col(&["분류", "category"]))),
        title: title.trim().to_owned(),
        paid_by_traveler_id: paid_by,
        amount_minor,
        currency,
        split_mode,
        splits,
        notes: text_at(row, col(&["메모", "비고", "notes", "memo"])),
        file_ids: Vec::new(),
    };
    if !w.admit(
        sheet,
        index,
        TripList::Expenses,
        out.expenses.len(),
        input.validate(),
    ) {
        return;
    }
    out.expenses.push(TripExpense {
        id: new_id(),
        expense_date: input.expense_date,
        category: input.category,
        title: input.title,
        paid_by_traveler_id: input.paid_by_traveler_id,
        amount_minor: input.amount_minor,
        currency: input.currency,
        split_mode: input.split_mode,
        splits: input
            .splits
            .into_iter()
            .map(|split| TripExpenseSplit {
                traveler_id: split.traveler_id,
                share_minor: split.share_minor,
                weight: split.weight,
            })
            .collect(),
        notes: input.notes,
        ..TripExpense::default()
    });
}

/// Reads the sheet of money over `settings`, the trip's defaults.
pub(super) fn import_money(
    sheet: &ParsedSheet,
    settings: TripSettings,
    w: &mut Warnings,
) -> SheetMoney {
    let mut out = SheetMoney::of_settings(settings);
    let mut settings_rows = SettingsRows::default();
    let mut section: Option<(RowKind, HashMap<String, usize>)> = None;
    for (index, row) in sheet.rows.iter().enumerate() {
        match row_kind(row) {
            RowKind::TravelerHeader => section = Some((RowKind::TravelerHeader, header_map(row))),
            RowKind::ExpenseHeader => {
                if !matches!(section, Some((RowKind::ExpenseHeader, _))) {
                    finish_settings(std::mem::take(&mut settings_rows), &mut out, w);
                }
                section = Some((RowKind::ExpenseHeader, header_map(row)));
            }
            RowKind::Other => match &section {
                None => read_setting(row, &mut settings_rows, &mut out, w),
                Some((RowKind::TravelerHeader, h)) => {
                    read_traveler(sheet, index, row, h, &mut out, w);
                }
                Some((_, h)) => read_expense(sheet, index, row, h, &mut out, w),
            },
        }
    }
    if !matches!(section, Some((RowKind::ExpenseHeader, _))) {
        finish_settings(settings_rows, &mut out, w);
    }
    out
}

fn date_cell(date: Option<&str>) -> Cell {
    Cell::text(date.unwrap_or_default())
}

/// The rows of the sheet of a trip's `title`, settings, travelers and expenses.
pub(super) fn export_rows(
    title: &str,
    settings: &TripSettings,
    travelers: &[TripTraveler],
    expenses: &[TripExpense],
) -> Vec<Vec<Cell>> {
    let rates: Vec<String> = settings
        .exchange_rates
        .iter()
        .map(|(code, rate)| format!("{code}={rate}"))
        .collect();
    let budget = settings.budget_home_minor.map_or(Cell::Empty, |minor| {
        Cell::Number(format_minor(minor, &settings.home_currency))
    });
    let mut rows = vec![
        vec![Cell::text("여행 설정"), Cell::text("값")],
        vec![Cell::text("여행 이름"), Cell::text(title)],
        vec![
            Cell::text("시작일"),
            date_cell(settings.start_date.as_deref()),
        ],
        vec![
            Cell::text("종료일"),
            date_cell(settings.end_date.as_deref()),
        ],
        vec![
            Cell::text("기준 통화"),
            Cell::text(settings.home_currency.clone()),
        ],
        vec![
            Cell::text("여행 통화"),
            Cell::text(settings.default_trip_currency.clone()),
        ],
        vec![Cell::text("환율"), Cell::text(rates.join("; "))],
        vec![Cell::text("예산(기준 통화)"), budget],
        Vec::new(),
        TRAVELER_HEADER
            .iter()
            .map(|title| Cell::text(*title))
            .collect(),
    ];
    let labels = traveler_export_labels(travelers);
    let name_of = |id: &str| labels.get(id).cloned().unwrap_or_default();
    for traveler in travelers {
        rows.push(vec![
            Cell::text(name_of(&traveler.id)),
            Cell::text(traveler.role.clone()),
            date_cell(traveler.active_from.as_deref()),
            date_cell(traveler.active_until.as_deref()),
        ]);
    }
    rows.push(Vec::new());
    rows.push(
        EXPENSE_HEADER
            .iter()
            .map(|title| Cell::text(*title))
            .collect(),
    );
    for expense in expenses {
        let detail: Vec<String> = expense
            .splits
            .iter()
            .map(|split| match expense.split_mode {
                TripExpenseSplitMode::ExactAmounts => format!(
                    "{}={}",
                    name_of(&split.traveler_id),
                    format_minor(split.share_minor, &expense.currency)
                ),
                _ => name_of(&split.traveler_id),
            })
            .collect();
        rows.push(vec![
            Cell::text(expense.expense_date.clone()),
            Cell::text(expense.title.clone()),
            Cell::text(category_label(expense.category)),
            Cell::text(
                expense
                    .paid_by_traveler_id
                    .as_deref()
                    .map_or_default(name_of),
            ),
            Cell::Number(format_minor(expense.amount_minor, &expense.currency)),
            Cell::text(expense.currency.clone()),
            Cell::text(split_mode_label(expense.split_mode)),
            Cell::text(detail.join("; ")),
            Cell::text(expense.notes.clone()),
        ]);
    }
    rows
}

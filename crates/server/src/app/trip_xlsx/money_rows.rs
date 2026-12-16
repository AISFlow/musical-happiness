//! The sheet of money (`2_경비_정산`): the trip's settings as label and value rows, its
//! travelers under a `동행자` header, and its expenses under the header of their table
//! (`날짜 | 내역 | 분류 | 결제자 | 금액 | 통화 | 분담 방식 | 분담 상세 | 메모`). Amounts are
//! written in major units of their currency, exactly; a payer and the travelers an
//! expense is split between are named by name.

use std::collections::HashMap;

use fvoci_model::{
    NewTripExpense, NewTripTraveler, TripExpense, TripExpenseSplit, TripExpenseSplitMode, TripList,
    TripSettings, TripSettingsUpdate, TripTraveler, new_id,
};

use super::money_settings::{SettingsRows, finish_settings, read_setting};
use super::money_values::{
    category_label, category_of, detail_name, expense_currency, format_minor, parse_minor,
    resolve_expense_splits, split_mode_label, synthesize_expense_title, traveler_export_labels,
    traveler_named,
};
use super::ooxml::{ParsedSheet, XlsxCell, parse_cell_date};
use super::writer::{Cell, unescape_formula};
use super::{
    Reading, Warnings, cell_at, find_col, header_map, is_blank_placeholder, is_blank_row, text_at,
};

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

/// The header of the settings block.
pub(super) const SETTINGS_HEADER: [&str; 2] = ["여행 설정", "값"];

/// The header of the travelers' block.
pub(super) const TRAVELER_HEADER: [&str; 4] = ["동행자", "역할", "합류일", "종료일"];

/// What the sheet gives.
#[derive(Debug, Default)]
pub(super) struct SheetMoney {
    pub(super) title: Option<String>,
    pub(super) settings: TripSettings,
    /// What the settings rows say, over a trip's own when written over one.
    pub(super) update: TripSettingsUpdate,
    pub(super) travelers: Vec<TripTraveler>,
    pub(super) expenses: Vec<TripExpense>,
    /// Whether the sheet explicitly carried a `시작일` / `종료일` row (even if blank).
    pub(super) explicit_start: bool,
    pub(super) explicit_end: bool,
    /// The date of the last expense read: a row without one is of the same day.
    last_date: Option<String>,
    /// Earliest dated Day note usable when the first expense omits its date and the trip
    /// has no explicit start date.
    fallback_date: Option<String>,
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

/// The labels of the travelers' columns past the first, as a header has them.
const TRAVELER_COLUMNS: [&str; 10] = [
    "역할",
    "합류일",
    "합류",
    "종료일",
    "종료",
    "role",
    "from",
    "until",
    "joined",
    "left",
];

/// What `row` is, read `under` the header of the section it is in, if any. Under the
/// travelers' header, a row is another only if a cell past its first names a column too:
/// a traveler may be named `Name`.
fn row_kind(row: &[XlsxCell], under: Option<&RowKind>) -> RowKind {
    let in_travelers = matches!(under, Some(RowKind::TravelerHeader));
    let label = |cell: &XlsxCell| cell.text.trim().to_lowercase();
    let first = row.first().map_or_default(label);
    if matches!(
        first.as_str(),
        "동행자" | "travelers" | "traveler" | "이름" | "name"
    ) && (!in_travelers
        || row
            .iter()
            .skip(1)
            .any(|cell| TRAVELER_COLUMNS.contains(&label(cell).as_str())))
    {
        return RowKind::TravelerHeader;
    }
    let h = header_map(row);
    let named = |aliases: &[&str]| aliases.iter().any(|alias| h.contains_key(*alias));
    if named(&["날짜", "date"]) && named(&["금액", "amount"]) {
        return RowKind::ExpenseHeader;
    }
    RowKind::Other
}

fn read_traveler_date(
    cell: Option<&XlsxCell>,
    row_number: usize,
    w: &mut Warnings,
) -> Option<String> {
    let cell = cell?;
    let text = unescape_formula(cell.text.trim());
    if is_blank_placeholder(text) {
        return None;
    }
    let date = parse_cell_date(cell);
    if date.is_none() {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: invalid traveler date {text:?}"
        ));
    }
    date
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
    if name.trim().is_empty() && is_blank_row(row) {
        return;
    }
    let row_number = index + 1;
    if name.trim().is_empty() {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: skipped (no traveler name)"
        ));
        return;
    }
    let input = NewTripTraveler {
        name: name.trim().to_owned(),
        sort_order: i32::try_from(out.travelers.len() + 1).unwrap_or(i32::MAX),
        user_id: None,
        role: text_at(row, find_col(h, &["역할", "role"])),
        active_from: read_traveler_date(
            cell_at(row, find_col(h, &["합류", "from"])),
            row_number,
            w,
        ),
        active_until: read_traveler_date(
            cell_at(row, find_col(h, &["종료", "until"])),
            row_number,
            w,
        ),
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
    if is_blank_row(row) {
        return;
    }
    let col = |aliases: &[&str]| find_col(h, aliases);
    let row_number = index + 1;
    let raw_title = text_at(row, col(&["내역", "항목", "title", "item"]));
    let raw_category = text_at(row, col(&["분류", "category"]));
    let raw_notes = text_at(row, col(&["메모", "비고", "notes", "memo"]));
    let currency = expense_currency(
        SHEET_NAME,
        &text_at(row, col(&["통화", "currency"])),
        &out.settings.default_trip_currency,
        row_number,
        w,
    );
    let Some(amount_minor) = parse_minor(&text_at(row, col(&["금액", "amount"])), &currency)
    else {
        let reason = if raw_title.trim().is_empty() {
            "no title or amount"
        } else {
            "no amount"
        };
        w.push(format!("{SHEET_NAME} row {row_number}: skipped ({reason})"));
        return;
    };
    let synthesized_title = raw_title.trim().is_empty();
    let title = if synthesized_title {
        synthesize_expense_title(&raw_category, &raw_notes)
    } else {
        raw_title.trim().to_owned()
    };
    let expense_date = match expense_date(cell_at(row, col(&["날짜", "date"])), out) {
        Ok(date) => date,
        Err(why) => {
            w.push(format!("{SHEET_NAME} row {row_number}: skipped ({why})"));
            return;
        }
    };
    out.last_date = Some(expense_date.clone());
    let payer = text_at(row, col(&["결제자", "payer", "paid"]));
    let paid_by = traveler_named(&out.travelers, &payer).map(|traveler| traveler.id.clone());
    if paid_by.is_none() && !is_blank_placeholder(&payer) {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: no traveler {:?} paid",
            payer.trim()
        ));
    }
    let raw_mode = text_at(row, col(&["분담 방식", "split mode", "split"]));
    let detail = text_at(row, col(&["분담 상세", "split detail", "shares"]));
    let (split_mode, splits) =
        match resolve_expense_splits(&raw_mode, &detail, &currency, &out.travelers) {
            Ok(resolved) => resolved,
            Err(why) => {
                w.push(format!("{SHEET_NAME} row {row_number}: skipped ({why})"));
                return;
            }
        };
    let input = NewTripExpense {
        expense_date,
        category: category_of(&raw_category),
        title,
        paid_by_traveler_id: paid_by,
        amount_minor,
        currency,
        split_mode,
        splits,
        notes: raw_notes,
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
    if synthesized_title {
        w.push(format!(
            "{SHEET_NAME} row {row_number}: no title, imported as {:?}",
            input.title
        ));
    }
    out.expenses.push(expense_from_input(input));
}

fn expense_from_input(input: NewTripExpense) -> TripExpense {
    TripExpense {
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
    }
}

/// The day of an expense whose date cell is `cell`: the date written, or for none the
/// day of the expense before it, the trip's first day, or the earliest dated Day note.
/// `Err` says why it has none: a date written wrong is no day, and not the day before it.
fn expense_date(cell: Option<&XlsxCell>, out: &SheetMoney) -> Result<String, String> {
    let text = cell.map_or("", |cell| unescape_formula(cell.text.trim()));
    if is_blank_placeholder(text) {
        out.last_date
            .clone()
            .or_else(|| out.settings.start_date.clone())
            .or_else(|| out.fallback_date.clone())
            .ok_or_else(|| "no date".to_owned())
    } else {
        cell.and_then(parse_cell_date)
            .ok_or_else(|| format!("invalid date {text:?}"))
    }
}

fn fallback_expense_date(
    out: &SheetMoney,
    reading: Reading,
    inferred_first_day: Option<&str>,
) -> Option<String> {
    if reading != Reading::New && out.explicit_start {
        return None;
    }
    inferred_first_day
        .filter(|first| {
            out.settings
                .end_date
                .as_deref()
                .is_none_or(|end| *first <= end)
        })
        .map(str::to_owned)
}

/// Reads the sheet of money over `settings`, the trip's defaults.
pub(super) fn import_money(
    sheet: &ParsedSheet,
    settings: TripSettings,
    reading: Reading,
    inferred_first_day: Option<&str>,
    w: &mut Warnings,
) -> SheetMoney {
    let mut out = SheetMoney::of_settings(settings);
    let mut settings_rows = SettingsRows::default();
    let mut settings_finished = false;
    let mut section: Option<(RowKind, HashMap<String, usize>)> = None;
    for (index, row) in sheet.rows.iter().enumerate() {
        match row_kind(row, section.as_ref().map(|(kind, _)| kind)) {
            RowKind::TravelerHeader => section = Some((RowKind::TravelerHeader, header_map(row))),
            RowKind::ExpenseHeader => {
                if !settings_finished {
                    finish_settings(std::mem::take(&mut settings_rows), &mut out, w);
                    out.fallback_date = fallback_expense_date(&out, reading, inferred_first_day);
                    settings_finished = true;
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
    if !settings_finished {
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
        SETTINGS_HEADER
            .iter()
            .map(|title| Cell::text(*title))
            .collect(),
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
            .map(|split| {
                let name = detail_name(&name_of(&split.traveler_id));
                match expense.split_mode {
                    TripExpenseSplitMode::ExactAmounts => {
                        format!(
                            "{name}={}",
                            format_minor(split.share_minor, &expense.currency)
                        )
                    }
                    _ => name,
                }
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

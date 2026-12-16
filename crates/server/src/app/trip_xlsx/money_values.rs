//! The values of the money sheet as it writes and reads them: currency codes, amounts
//! in major units, exactly, and the labels of categories and split modes in either
//! language.

use std::collections::{HashMap, HashSet};

use fvoci_model::{
    TRIP_MAX_CURRENCY_CHARS, TRIP_MAX_TITLE_CHARS, TripExpenseCategory, TripExpenseSplitInput,
    TripExpenseSplitMode, TripTraveler, currency_minor_exponent,
};

use super::{Warnings, is_blank_placeholder, matches_any};

/// An ASCII currency code (`2..=TRIP_MAX_CURRENCY_CHARS` letters), upper-cased, if `text` is one.
pub(super) fn currency_code(text: &str) -> Option<String> {
    let code = text.trim();
    ((2..=TRIP_MAX_CURRENCY_CHARS).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_alphabetic()))
    .then(|| code.to_ascii_uppercase())
}

/// Resolves an expense currency cell or falls back to `fallback` (warning on invalid text).
pub(super) fn expense_currency(
    sheet: &str,
    raw: &str,
    fallback: &str,
    row_number: usize,
    w: &mut Warnings,
) -> String {
    if let Some(code) = currency_code(raw) {
        return code;
    }
    if !is_blank_placeholder(raw) {
        w.push(format!(
            "{sheet} row {row_number}: unrecognized currency {:?}, using {fallback}",
            raw.trim()
        ));
    }
    fallback.to_owned()
}

/// Export labels for travelers: preserves unique names verbatim and disambiguates exact
/// duplicate names as `Name (#2)`, `Name (#3)`, ... so payers and splits round-trip.
pub(super) fn traveler_export_labels(travelers: &[TripTraveler]) -> HashMap<&str, String> {
    let mut seen_exact: HashSet<String> = HashSet::new();
    let mut taken: HashSet<String> = travelers
        .iter()
        .map(|t| t.name.trim().to_ascii_lowercase())
        .collect();
    let mut labels = HashMap::with_capacity(travelers.len());
    for traveler in travelers {
        let base = traveler.name.trim();
        if seen_exact.insert(base.to_owned()) {
            labels.insert(traveler.id.as_str(), traveler.name.clone());
            continue;
        }
        let mut suffix = 2_usize;
        loop {
            let candidate = format!("{base} (#{suffix})");
            if taken.insert(candidate.to_ascii_lowercase()) {
                labels.insert(traveler.id.as_str(), candidate);
                break;
            }
            suffix += 1;
        }
    }
    labels
}

/// A traveler's name as a split detail cell writes it: `\` and `;` escaped (`\\`,
/// `\;`), so that a name with a `;` in it is read back as one name.
pub(super) fn detail_name(name: &str) -> String {
    let mut written = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | ';') {
            written.push('\\');
        }
        written.push(ch);
    }
    written
}

/// The parts of a split detail cell, trimmed, the empty left out: it is split at each
/// `;` and line break that is not escaped, and `\;` is a `;` of a name and `\\` a
/// `\`; any other `\` is itself.
fn detail_parts(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => match chars.next_if(|next| matches!(next, '\\' | ';')) {
                Some(escaped) => part.push(escaped),
                None => part.push('\\'),
            },
            ';' | '\n' => parts.push(std::mem::take(&mut part)),
            _ => part.push(ch),
        }
    }
    parts.push(part);
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Splits an `EqualSelected` detail cell into traveler names ([`detail_parts`]): at
/// `;` and line breaks, so that names with commas (`"Kim, Min"`) stay whole, and at `,`
/// only where there are none and the whole cell is no traveler's name.
pub(super) fn split_equal_tokens(raw: &str, known: impl Fn(&str) -> bool) -> Vec<String> {
    let parts = detail_parts(raw);
    if raw.contains([';', '\n']) {
        return parts;
    }
    let Some(whole) = parts.into_iter().next() else {
        return Vec::new();
    };
    if known(&whole) || !whole.contains(',') {
        return vec![whole];
    }
    whole
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn traveler_named<'a>(
    travelers: &'a [TripTraveler],
    name: &str,
) -> Option<&'a TripTraveler> {
    let name = name.trim();
    travelers
        .iter()
        .find(|t| t.name.trim() == name)
        .or_else(|| {
            travelers
                .iter()
                .find(|t| t.name.trim().eq_ignore_ascii_case(name))
        })
}

fn pick_traveler<'a>(
    travelers: &'a [TripTraveler],
    name: &str,
    seen: &HashSet<&str>,
) -> Option<&'a TripTraveler> {
    let name = name.trim();
    travelers
        .iter()
        .find(|t| !seen.contains(t.id.as_str()) && t.name.trim() == name)
        .or_else(|| {
            travelers
                .iter()
                .find(|t| !seen.contains(t.id.as_str()) && t.name.trim().eq_ignore_ascii_case(name))
        })
        .or_else(|| traveler_named(travelers, name))
}

/// The splits a cell names: `Alice; Bob` between the named, or `Alice=12.50; Bob=7.50`
/// in amounts, a name's `;` and `\` escaped ([`detail_name`]); an error names a
/// traveler the sheet has not.
pub(super) fn splits_of(
    raw: &str,
    mode: TripExpenseSplitMode,
    currency: &str,
    travelers: &[TripTraveler],
) -> Result<Vec<TripExpenseSplitInput>, String> {
    if mode == TripExpenseSplitMode::AllActiveOnDate
        || raw.trim().is_empty()
        || (is_blank_placeholder(raw) && traveler_named(travelers, raw).is_none())
    {
        return Ok(Vec::new());
    }
    let parts = if mode == TripExpenseSplitMode::ExactAmounts {
        detail_parts(raw)
    } else {
        split_equal_tokens(raw, |name| traveler_named(travelers, name).is_some())
    };
    let mut splits = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for part in &parts {
        let (name, amount) = match mode {
            TripExpenseSplitMode::ExactAmounts => {
                part.rsplit_once(['=', ':']).unwrap_or((part, ""))
            }
            _ => (part.as_str(), ""),
        };
        let traveler = pick_traveler(travelers, name, &seen)
            .ok_or_else(|| format!("no traveler {:?}", name.trim()))?;
        if !seen.insert(traveler.id.as_str()) {
            if mode == TripExpenseSplitMode::ExactAmounts {
                return Err(format!("duplicate traveler {:?}", traveler.name));
            }
            continue;
        }
        let share_minor = if mode == TripExpenseSplitMode::ExactAmounts {
            parse_minor(amount, currency)
                .ok_or_else(|| format!("no amount for {:?}", traveler.name))?
        } else {
            0
        };
        splits.push(TripExpenseSplitInput {
            traveler_id: traveler.id.clone(),
            share_minor,
            weight: 1,
        });
    }
    Ok(splits)
}

/// `minor` units of `currency` in major units, exactly: `123450` USD is `1234.50`.
pub(super) fn format_minor(minor: i64, currency: &str) -> String {
    let digits = usize::try_from(currency_minor_exponent(currency)).unwrap_or(2);
    if digits == 0 {
        return minor.to_string();
    }
    let scale = 10_u64.pow(u32::try_from(digits).unwrap_or(2));
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    format!("{sign}{}.{:0digits$}", abs / scale, abs % scale)
}

/// An amount as written (`1234.50`, `1,234.5`, `$45`, `₩12000`) in minor units of
/// `currency`: exactly when it has no more decimals than the currency, rounded when it
/// has; none if it is no amount or is below zero.
pub(super) fn parse_minor(raw: &str, currency: &str) -> Option<i64> {
    let cleaned: String = raw
        .chars()
        .filter(|ch| !matches!(ch, ',' | ' ' | '$' | '₩' | '€' | '£' | '¥'))
        .collect();
    if cleaned.is_empty() || cleaned.starts_with('-') {
        return None;
    }
    let digits = usize::try_from(currency_minor_exponent(currency)).unwrap_or(2);
    let (whole, fraction) = cleaned.split_once('.').unwrap_or((&cleaned, ""));
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if !whole.is_empty() && all_digits(whole) && all_digits(fraction) && fraction.len() <= digits {
        let padded = format!("{whole}{fraction:0<digits$}");
        return padded.parse().ok();
    }
    let major: f64 = cleaned.parse().ok()?;
    if !major.is_finite() || major < 0.0 {
        return None;
    }
    let scale = 10_f64.powi(i32::try_from(digits).unwrap_or(2));
    format!("{:.0}", (major * scale).round()).parse().ok()
}

/// The category a cell names, in either language.
pub(super) fn category_of(raw: &str) -> TripExpenseCategory {
    if is_blank_placeholder(raw) {
        return TripExpenseCategory::Other;
    }
    let s = raw.trim().to_lowercase();
    if matches_any(&s, &["숙", "호텔", "lodging", "hotel"]) {
        TripExpenseCategory::Lodging
    } else if matches_any(
        &s,
        &[
            "교통",
            "항공",
            "주유",
            "렌트",
            "transport",
            "fuel",
            "flight",
        ],
    ) {
        TripExpenseCategory::Transport
    } else if matches_any(&s, &["식", "밥", "카페", "food", "meal"]) {
        TripExpenseCategory::Food
    } else if matches_any(&s, &["입장", "티켓", "ticket"]) {
        TripExpenseCategory::Tickets
    } else if matches_any(&s, &["쇼핑", "shopping"]) {
        TripExpenseCategory::Shopping
    } else if matches_any(&s, &["보험", "비자", "insurance"]) {
        TripExpenseCategory::Insurance
    } else {
        TripExpenseCategory::Other
    }
}

/// The label the sheet writes a category as.
pub(super) fn category_label(category: TripExpenseCategory) -> &'static str {
    match category {
        TripExpenseCategory::Lodging => "숙박",
        TripExpenseCategory::Transport => "교통",
        TripExpenseCategory::Food => "식비",
        TripExpenseCategory::Tickets => "입장권",
        TripExpenseCategory::Shopping => "쇼핑",
        TripExpenseCategory::Insurance => "보험",
        TripExpenseCategory::Other => "기타",
    }
}

pub(super) fn split_mode_of(raw: &str) -> TripExpenseSplitMode {
    if is_blank_placeholder(raw) {
        return TripExpenseSplitMode::AllActiveOnDate;
    }
    let s = raw.trim().to_lowercase();
    if matches_any(&s, &["금액", "exact"]) {
        TripExpenseSplitMode::ExactAmounts
    } else if matches_any(&s, &["균등", "선택", "equal", "selected"]) {
        TripExpenseSplitMode::EqualSelected
    } else {
        TripExpenseSplitMode::AllActiveOnDate
    }
}

pub(super) fn split_mode_label(mode: TripExpenseSplitMode) -> &'static str {
    match mode {
        TripExpenseSplitMode::AllActiveOnDate => "전원",
        TripExpenseSplitMode::EqualSelected => "균등",
        TripExpenseSplitMode::ExactAmounts => "금액 지정",
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars()
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Synthesizes a non-empty expense title when `내역` was left blank on a priced row:
/// raw category if given, else first non-empty memo line, else the default `기타` label.
pub(super) fn synthesize_expense_title(raw_category: &str, raw_notes: &str) -> String {
    if !is_blank_placeholder(raw_category) {
        let cat = truncate_chars(raw_category.trim(), TRIP_MAX_TITLE_CHARS);
        if !cat.is_empty() {
            return cat;
        }
    }
    if let Some(line) = raw_notes
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    {
        let note = truncate_chars(line, TRIP_MAX_TITLE_CHARS);
        if !note.is_empty() {
            return note;
        }
    }
    category_label(TripExpenseCategory::Other).to_owned()
}

/// Resolves an expense's split mode and participant list, falling back `균등` with a blank
/// or placeholder detail cell to `전원` (`AllActiveOnDate`).
pub(super) fn resolve_expense_splits(
    raw_mode: &str,
    detail: &str,
    currency: &str,
    travelers: &[TripTraveler],
) -> Result<(TripExpenseSplitMode, Vec<TripExpenseSplitInput>), String> {
    let split_mode = split_mode_of(raw_mode);
    if split_mode == TripExpenseSplitMode::EqualSelected
        && traveler_named(travelers, detail).is_none()
        && is_blank_placeholder(detail)
    {
        return Ok((TripExpenseSplitMode::AllActiveOnDate, Vec::new()));
    }
    let splits = splits_of(detail, split_mode, currency, travelers)?;
    Ok((split_mode, splits))
}

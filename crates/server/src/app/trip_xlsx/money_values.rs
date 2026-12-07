//! The values of the money sheet as it writes and reads them: currency codes, amounts
//! in major units, exactly, and the labels of categories and split modes in either
//! language.

use fvoci_model::{TripExpenseCategory, TripExpenseSplitMode, currency_minor_exponent};

use super::matches_any;

/// A three-letter currency code, upper-cased, if `text` is one.
pub(super) fn currency_code(text: &str) -> Option<String> {
    let code = text.trim();
    (code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| code.to_ascii_uppercase())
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

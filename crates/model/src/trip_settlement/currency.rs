//! How many decimals the amounts of a currency have: the minor units of ISO 4217.

/// How many digits of an amount in minor units of the currency `code`, in either case,
/// are its decimals.
///
/// Those of ISO 4217 (list one as published on 2026-09-17) for every currency a payment
/// is made in; 2, as most have, for a code that names none.
#[must_use]
pub fn currency_minor_exponent(code: &str) -> u32 {
    match code.to_ascii_uppercase().as_str() {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::currency_minor_exponent;
    use crate::trip_settlement::convert_to_home_minor;

    /// 1 major unit is `10^exponent` minor units: a wrong exponent settles an amount 10,
    /// 100 or 1000 times over.
    #[test]
    fn an_amount_converts_by_the_decimals_of_both_currencies() {
        for (minor, currency, home, rate, converted) in [
            // 1,000 CFA francs, which have no centimes, at 2.3 won.
            (1_000, "XOF", "KRW", 2.3, 2_300),
            (1_000, "xaf", "KRW", 2.3, 2_300),
            // 1,234.50 forints at 3.8 won: ISO counts their fillér, though none is minted.
            (123_450, "HUF", "KRW", 3.8, 4_691),
            // 1.500 dinars of Iraq and of Libya.
            (1_500, "IQD", "KRW", 1_000.0, 1_500),
            (1_500, "LYD", "USD", 0.2, 30),
            // Into a currency of another number of decimals: 10.00 USD.
            (1_000, "USD", "HUF", 350.0, 350_000),
            (1_000, "USD", "XPF", 110.0, 1_100),
            (1_000, "USD", "LYD", 4.85, 48_500),
        ] {
            let rates = BTreeMap::from([(currency.to_ascii_uppercase(), rate)]);
            assert_eq!(
                convert_to_home_minor(minor, currency, home, &rates),
                Some(converted),
                "{minor} {currency} in {home}"
            );
        }
    }

    #[test]
    fn a_code_is_read_in_either_case_and_an_unknown_one_has_two_decimals() {
        for (code, exponent) in [("krw", 0), ("Kwd", 3), ("huf", 2), ("FOOBAR", 2), ("", 2)] {
            assert_eq!(currency_minor_exponent(code), exponent, "{code:?}");
        }
    }
}

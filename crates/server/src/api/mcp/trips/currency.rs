//! The currencies an agent records an expense in, and how many decimals each has: those
//! of ISO 4217 (list one as published on 2026-09-17) that payments are made in. The
//! settlement of a trip ([`currency_minor_exponent`]) counts the same decimals. A code
//! that names none of them is neither written nor read as an amount here, as nothing
//! says how many decimals it has.

use fvoci_model::currency_minor_exponent;

use crate::error::AppError;

/// The currencies without decimals.
const WHOLE: &str = "BIF CLP DJF GNF ISK JPY KMF KRW PYG RWF UGX UYI VND VUV XAF XOF XPF";

/// The currencies of two decimals.
const CENTS: &str = "AED AFN ALL AMD AOA ARS AUD AWG AZN BAM BBD BDT BMD BND BOB BRL BSD \
    BTN BWP BYN BZD CAD CDF CHF CNY COP CRC CUP CVE CZK DKK DOP DZD EGP ERN ETB EUR FJD FKP \
    GBP GEL GHS GIP GMD GTQ GYD HKD HNL HTG HUF IDR ILS INR IRR JMD KES KGS KHR KPW KYD KZT LAK \
    LBP LKR LRD LSL MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK \
    NPR NZD PAB PEN PGK PHP PKR PLN QAR RON RSD RUB SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD \
    SSP STN SVC SYP SZL THB TJS TMT TOP TRY TTD TWD TZS UAH USD UYU UZS VED VES WST XCD XCG \
    YER ZAR ZMW ZWG";

/// The currencies of three decimals.
const MILS: &str = "BHD IQD JOD KWD LYD OMR TND";

/// A currency whose amounts are read, written and settled alike: how many digits of an
/// amount in its minor units are its decimals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Currency(usize);

/// Whether `list` holds `code`.
fn has(list: &str, code: &str) -> bool {
    list.split_ascii_whitespace().any(|listed| listed == code)
}

impl Currency {
    /// The currency `code`, in either case; `None` for a code that names none.
    pub(super) fn of(code: &str) -> Option<Self> {
        let code = code.trim().to_ascii_uppercase();
        [(WHOLE, 0), (CENTS, 2), (MILS, 3)]
            .into_iter()
            .find(|(list, _)| has(list, &code))
            .map(|(_, decimals)| Self(decimals))
    }

    /// The currency `code`, for an amount that is to be written in it.
    ///
    /// # Errors
    ///
    /// Returns 400 at `currency` for one [`Currency::of`] does not know.
    pub(super) fn to_write(code: &str) -> Result<Self, AppError> {
        Self::of(code).ok_or_else(|| {
            let code: String = code.trim().chars().take(8).collect();
            AppError::bad_request(format_args!(
                "{code:?} is no ISO 4217 currency an expense is paid in"
            ))
            .with_field("currency")
        })
    }

    /// How many decimals its amounts have.
    pub(super) fn decimals(self) -> usize {
        self.0
    }

    /// `minor` units as people write them (`12.34`).
    pub(super) fn major_of(self, minor: i64) -> String {
        if self.0 == 0 {
            return minor.to_string();
        }
        let sign = if minor < 0 { "-" } else { "" };
        let width = self.0 + 1;
        let digits = format!("{:0>width$}", minor.unsigned_abs());
        let (whole, fraction) = digits.split_at(digits.len() - self.0);
        format!("{sign}{whole}.{fraction}")
    }

    /// `amount` in minor units, read from its decimal digits so that no rounding comes
    /// in; `None` for one with more decimals than the currency has, or out of any range.
    pub(super) fn minor_of(self, amount: f64) -> Option<i64> {
        let decimals = self.0;
        let text = amount.to_string();
        let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
        if fraction.len() > decimals {
            return None;
        }
        format!("{whole}{fraction:0<decimals$}").parse().ok()
    }
}

/// How many digits of an amount in minor units of the home currency `code` are its
/// decimals; `None` for a code that names no currency.
pub(super) fn home_digits(code: &str) -> Option<u32> {
    Currency::of(code).map(|_| currency_minor_exponent(code.trim()))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn known(code: &str) -> Currency {
        Currency::of(code).unwrap_or_else(|| panic!("{code}"))
    }

    #[test]
    fn an_amount_is_read_and_written_with_the_decimals_of_its_currency() {
        for (amount, currency, minor, text) in [
            (12.34, "USD", 1234, "12.34"),
            (12.5, " usd ", 1250, "12.50"),
            (0.07, "EUR", 7, "0.07"),
            (0.0, "USD", 0, "0.00"),
            (12_000.0, "KRW", 12_000, "12000"),
            (980.0, "JPY", 980, "980"),
            (1.234, "KWD", 1234, "1.234"),
            (0.5, "BHD", 500, "0.500"),
            (1.5, "IQD", 1500, "1.500"),
            (0.25, "LYD", 250, "0.250"),
            (1_234.5, "HUF", 123_450, "1234.50"),
            (12_000.0, "xof", 12_000, "12000"),
            (1_234_567_890.12, "USD", 123_456_789_012, "1234567890.12"),
        ] {
            let of = known(currency);
            assert_eq!(of.minor_of(amount), Some(minor), "{amount} {currency}");
            assert_eq!(of.major_of(minor), text, "{minor} {currency}");
        }
        for (amount, currency) in [
            (12.345, "USD"),
            (0.5, "KRW"),
            (0.5, "XAF"),
            (1.234, "HUF"),
            (1.2345, "IQD"),
            (980.5, "JPY"),
            (1.2345, "JOD"),
            (1e300, "USD"),
            (f64::NAN, "USD"),
        ] {
            let read = known(currency).minor_of(amount);
            assert_eq!(read, None, "{amount} {currency}");
        }
        assert_eq!(known("USD").major_of(-5), "-0.05");
    }

    /// What is written here is settled by the model: a currency whose decimals the two
    /// count differently would have its amounts settled wrong.
    #[test]
    fn every_currency_has_the_decimals_it_is_settled_with() {
        let mut codes = BTreeSet::new();
        for list in [WHOLE, CENTS, MILS] {
            for code in list.split_ascii_whitespace() {
                let decimals = known(code).decimals();
                let settled = usize::try_from(currency_minor_exponent(code));
                assert_eq!(settled, Ok(decimals), "{code}");
                assert!(codes.insert(code), "{code} is listed twice");
            }
        }
        let count = codes.len();
        assert_eq!(count, 156, "the payment currencies of ISO 4217");
    }

    /// Codes ISO 4217 lists no payment in (funds, metals, a test) are refused with those
    /// it does not list.
    #[test]
    fn a_code_that_names_no_currency_is_refused() {
        for code in [
            "FOOBAR", "", "XXX", "XAU", "XTS", "CLF", "UYW", "US", "USD EUR", "원화",
        ] {
            let refused = Currency::to_write(code).expect_err(code);
            assert!(refused.to_string().contains("no ISO 4217"), "{refused}");
            assert_eq!(home_digits(code), None, "{code}");
        }
    }

    #[test]
    fn the_home_currency_is_counted_by_its_own_decimals() {
        for (code, digits) in [("KRW", 0), (" xpf ", 0), ("USD", 2), ("HUF", 2), ("LYD", 3)] {
            assert_eq!(home_digits(code), Some(digits), "{code}");
        }
    }
}

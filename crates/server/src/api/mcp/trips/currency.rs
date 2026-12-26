//! The currencies an agent records an expense in, and how many decimals each has: ISO
//! 4217 (list one as published on 2026-09-17), but for those whose minor units the
//! settlement of a trip ([`currency_minor_exponent`]) counts otherwise. An amount in one
//! of those would be settled 10 or 100 times over, so it is neither written nor read as
//! an amount here.

use fvoci_model::currency_minor_exponent;

use crate::error::AppError;

/// The currencies without decimals.
const WHOLE: &str = "CLP ISK JPY KRW PYG RWF UGX VND";

/// The currencies of two decimals.
const CENTS: &str = "AED AFN ALL AMD AOA ARS AUD AWG AZN BAM BBD BDT BMD BND BOB BRL BSD \
    BTN BWP BYN BZD CAD CDF CHF CNY COP CRC CUP CVE CZK DKK DOP DZD EGP ERN ETB EUR FJD FKP \
    GBP GEL GHS GIP GMD GTQ GYD HKD HNL HTG IDR ILS INR IRR JMD KES KGS KHR KPW KYD KZT LAK \
    LBP LKR LRD LSL MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK \
    NPR NZD PAB PEN PGK PHP PKR PLN QAR RON RSD RUB SAR SBD SCR SDG SEK SGD SHP SLE SOS SRD \
    SSP STN SVC SYP SZL THB TJS TMT TOP TRY TTD TWD TZS UAH USD UYU UZS VED VES WST XCD XCG \
    YER ZAR ZMW ZWG";

/// The currencies of three decimals.
const MILS: &str = "BHD JOD KWD OMR TND";

/// The forint, of two decimals by ISO 4217 and of none in how people pay and in a
/// trip's settlement: an amount is taken as people write it, and not in minor units,
/// which say one thing there and another here.
const FORINT: &str = "HUF";

/// Real currencies whose minor units a trip's settlement counts otherwise.
const COUNTED_OTHERWISE: &str = "BIF DJF GNF IQD KMF LYD UYI VUV XAF XOF XPF";

/// A currency whose amounts are read, written and settled alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Currency {
    /// How many digits of an amount in its minor units are its decimals.
    decimals: usize,
    /// Whether its minor units are those of ISO 4217 too.
    minor_is_iso: bool,
}

/// Whether `list` holds `code`.
fn has(list: &str, code: &str) -> bool {
    list.split_ascii_whitespace().any(|listed| listed == code)
}

impl Currency {
    /// The currency `code`, in either case; `None` for one that is none, or whose
    /// amounts are not read alike everywhere.
    pub(super) fn of(code: &str) -> Option<Self> {
        let code = code.trim().to_ascii_uppercase();
        let (decimals, minor_is_iso) = match code.as_str() {
            FORINT => (0, false),
            whole if has(WHOLE, whole) => (0, true),
            cents if has(CENTS, cents) => (2, true),
            mils if has(MILS, mils) => (3, true),
            _ => return None,
        };
        Some(Self {
            decimals,
            minor_is_iso,
        })
    }

    /// The currency `code`, for an amount that is to be written in it.
    ///
    /// # Errors
    ///
    /// Returns 400 at `currency` for one [`Currency::of`] does not know.
    pub(super) fn to_write(code: &str) -> Result<Self, AppError> {
        Self::of(code).ok_or_else(|| {
            let code: String = code.trim().chars().take(8).collect();
            let why = if has(COUNTED_OTHERWISE, &code.to_ascii_uppercase()) {
                "is not recorded by a tool yet: its decimals would be settled wrong"
            } else {
                "is no ISO 4217 currency an expense is paid in"
            };
            AppError::bad_request(format_args!("{code:?} {why}")).with_field("currency")
        })
    }

    /// How many decimals its amounts have.
    pub(super) fn decimals(self) -> usize {
        self.decimals
    }

    /// Whether an amount may be given in its minor units.
    pub(super) fn takes_minor(self) -> bool {
        self.minor_is_iso
    }

    /// `minor` units as people write them (`12.34`).
    pub(super) fn major_of(self, minor: i64) -> String {
        if self.decimals == 0 {
            return minor.to_string();
        }
        let sign = if minor < 0 { "-" } else { "" };
        let width = self.decimals + 1;
        let digits = format!("{:0>width$}", minor.unsigned_abs());
        let (whole, fraction) = digits.split_at(digits.len() - self.decimals);
        format!("{sign}{whole}.{fraction}")
    }

    /// `amount` in minor units, read from its decimal digits so that no rounding comes
    /// in; `None` for one with more decimals than the currency has, or out of any range.
    pub(super) fn minor_of(self, amount: f64) -> Option<i64> {
        let decimals = self.decimals;
        let text = amount.to_string();
        let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
        if fraction.len() > decimals {
            return None;
        }
        format!("{whole}{fraction:0<decimals$}").parse().ok()
    }
}

/// How many digits of an amount in minor units of the home currency `code` are its
/// decimals; `None` where they are not counted alike everywhere.
pub(super) fn home_digits(code: &str) -> Option<u32> {
    Currency::of(code).map(|_| currency_minor_exponent(code.trim()))
}

#[cfg(test)]
mod tests {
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
            (4500.0, "HUF", 4500, "4500"),
            (1.234, "KWD", 1234, "1.234"),
            (0.5, "BHD", 500, "0.500"),
            (1_234_567_890.12, "USD", 123_456_789_012, "1234567890.12"),
        ] {
            let of = known(currency);
            assert_eq!(of.minor_of(amount), Some(minor), "{amount} {currency}");
            assert_eq!(of.major_of(minor), text, "{minor} {currency}");
        }
        for (amount, currency) in [
            (12.345, "USD"),
            (0.5, "KRW"),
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

    /// What is written here is settled by the model: a currency either counts otherwise
    /// than the other would settle an amount wrong.
    #[test]
    fn every_currency_has_the_decimals_it_is_settled_with() {
        let mut count = 0;
        for list in [WHOLE, CENTS, MILS, FORINT] {
            for code in list.split_ascii_whitespace() {
                let decimals = known(code).decimals();
                let settled = usize::try_from(currency_minor_exponent(code));
                assert_eq!(settled, Ok(decimals), "{code}");
                count += 1;
            }
        }
        assert_eq!(count, 145, "each of the lists");
    }

    #[test]
    fn a_currency_that_is_none_or_is_settled_otherwise_is_refused() {
        for code in ["IQD", "xof", "LYD", "VUV"] {
            let refused = Currency::to_write(code).expect_err(code);
            assert!(refused.to_string().contains("not recorded"), "{refused}");
        }
        for code in ["FOOBAR", "", "XXX", "XAU", "CLF", "US", "원화"] {
            let refused = Currency::to_write(code).expect_err(code);
            assert!(refused.to_string().contains("no ISO 4217"), "{refused}");
        }
        for code in COUNTED_OTHERWISE.split_ascii_whitespace() {
            assert_eq!(Currency::of(code), None, "{code}");
            assert_eq!(home_digits(code), None, "{code}");
        }
        assert_eq!(home_digits("KRW"), Some(0));
        assert_eq!(home_digits("USD"), Some(2));
    }
}

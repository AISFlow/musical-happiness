//! Times as the database keeps them: a `timestamptz`. The model counts the milliseconds
//! since the Unix epoch, so a time crosses to PostgreSQL through [`PgTime`], which binds
//! and reads them as a `timestamptz` without loss.
//!
//! A time the database holds lies in [`EARLIEST_MILLIS`]`..=`[`LATEST_MILLIS`], what
//! a `timestamptz` holds, or is one of its two ends: `i64::MAX`, after every time, is
//! PostgreSQL's `infinity`, and `i64::MIN`, before every time, its `-infinity`, whose
//! binary forms they are. [`super::Time`] refuses any other.

use fvoci_model::product_stats::UtcDay;
use sqlx::encode::IsNull;
use sqlx::error::BoxDynError;
use sqlx::postgres::types::Oid;
use sqlx::postgres::{PgArgumentBuffer, PgTypeInfo, PgValueFormat, PgValueRef, Postgres};
use sqlx::{Decode, Encode, Type};

/// The earliest time a `timestamptz` holds: midnight UTC of 24 November 4714 BC, the
/// first day of the Julian days PostgreSQL counts from.
pub(crate) const EARLIEST_MILLIS: i64 = -210_866_803_200_000;

/// The latest time a `timestamptz` holds: the last millisecond of 294276 AD, UTC.
pub(crate) const LATEST_MILLIS: i64 = 9_224_318_015_999_999;

/// The earliest time a `timestamptz` holds, in microseconds since the Unix epoch.
pub(crate) const EARLIEST_MICROS: i64 = -210_866_803_200_000_000;

/// The latest finite time representable in Unix epoch microseconds (`i64::MAX` is reserved
/// for PostgreSQL's `infinity`).
pub(crate) const LATEST_MICROS: i64 = i64::MAX - 1;

/// Midnight UTC of 1 January 2000, from which PostgreSQL counts the microseconds of a
/// `timestamptz`, in milliseconds since the Unix epoch.
const POSTGRES_EPOCH_MILLIS: i64 = 946_684_800_000;

/// Midnight UTC of 1 January 2000, in microseconds since the Unix epoch.
const POSTGRES_EPOCH_MICROS: i64 = POSTGRES_EPOCH_MILLIS * MICROS_A_MILLI;

/// The type `date` of PostgreSQL, by its fixed identifier (`pg_type.oid`).
const DATE: Oid = Oid(1082);

/// The type `timestamptz` of PostgreSQL, by its fixed identifier (`pg_type.oid`).
const TIMESTAMPTZ: Oid = Oid(1184);

/// Milliseconds in one UTC day.
const MILLIS_A_DAY: i64 = 86_400_000;

/// Microseconds in a millisecond.
const MICROS_A_MILLI: i64 = 1000;

/// Whether `millis` is a time the database holds: one of the range of a `timestamptz`,
/// or an end that is no time (`infinity`, `-infinity`).
pub(crate) fn holds(millis: i64) -> bool {
    is_an_end(millis) || (EARLIEST_MILLIS..=LATEST_MILLIS).contains(&millis)
}

/// Whether `micros` (Unix epoch microseconds) is a time the database holds, or an end
/// (`infinity`, `-infinity`).
pub(crate) fn holds_micros(micros: i64) -> bool {
    is_an_end(micros) || (EARLIEST_MICROS..=LATEST_MICROS).contains(&micros)
}

/// Whether `value`, milliseconds or microseconds alike, is `infinity` or `-infinity`.
fn is_an_end(value: i64) -> bool {
    value == i64::MAX || value == i64::MIN
}

/// A time bound to or read from a `timestamptz` of PostgreSQL, in milliseconds since the
/// Unix epoch.
///
/// It is sent as PostgreSQL's binary form, the microseconds since 2000 in eight bytes,
/// and read from it: a time PostgreSQL made finer than a millisecond reads as the
/// millisecond it falls in. The two ends of the eight bytes are the two ends of the
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PgTime(pub(crate) i64);

impl Type<Postgres> for PgTime {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ)
    }
}

impl Encode<'_, Postgres> for PgTime {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let micros = if is_an_end(self.0) {
            self.0
        } else {
            self.0
                .checked_sub(POSTGRES_EPOCH_MILLIS)
                .and_then(|millis| millis.checked_mul(MICROS_A_MILLI))
                .filter(|_| holds(self.0))
                .ok_or_else(|| format!("{} ms is no time a timestamptz holds", self.0))?
        };
        <i64 as Encode<'_, Postgres>>::encode_by_ref(&micros, buf)
    }

    fn size_hint(&self) -> usize {
        size_of::<i64>()
    }
}

impl Decode<'_, Postgres> for PgTime {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        // A statement with parameters answers in the binary form, and the store binds
        // every value.
        if !matches!(value.format(), PgValueFormat::Binary) {
            return Err("a timestamptz in text, which the store does not ask for".into());
        }
        let micros = <i64 as Decode<'_, Postgres>>::decode(value)?;
        if is_an_end(micros) {
            return Ok(Self(micros));
        }
        Ok(Self(
            micros.div_euclid(MICROS_A_MILLI) + POSTGRES_EPOCH_MILLIS,
        ))
    }
}

/// A `timestamptz` kept at PostgreSQL's full microsecond resolution: the raw signed
/// 64-bit integer of its binary wire form (microseconds since 2000-01-01 UTC, or
/// `i64::MAX` / `i64::MIN` for `infinity` / `-infinity`). Used for exact keyset cursors
/// so sub-millisecond timestamps round-trip without rounding or floating-point loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PgExactTime(pub(crate) i64);

impl Type<Postgres> for PgExactTime {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ)
    }
}

impl Encode<'_, Postgres> for PgExactTime {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        <i64 as Encode<'_, Postgres>>::encode_by_ref(&self.0, buf)
    }

    fn size_hint(&self) -> usize {
        size_of::<i64>()
    }
}

impl Decode<'_, Postgres> for PgExactTime {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        if !matches!(value.format(), PgValueFormat::Binary) {
            return Err("a timestamptz in text, which the store does not ask for".into());
        }
        Ok(Self(<i64 as Decode<'_, Postgres>>::decode(value)?))
    }
}

/// A time bound to or read from a `timestamptz` of PostgreSQL, in exact microseconds
/// since the Unix epoch (without sub-millisecond truncation), for lossless keyset cursors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PgTimeMicros(pub(crate) i64);

impl Type<Postgres> for PgTimeMicros {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(TIMESTAMPTZ)
    }
}

impl Encode<'_, Postgres> for PgTimeMicros {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        let micros = if is_an_end(self.0) {
            self.0
        } else {
            self.0
                .checked_sub(POSTGRES_EPOCH_MICROS)
                .filter(|_| holds_micros(self.0))
                .ok_or_else(|| format!("{} us is no time a timestamptz holds", self.0))?
        };
        <i64 as Encode<'_, Postgres>>::encode_by_ref(&micros, buf)
    }

    fn size_hint(&self) -> usize {
        size_of::<i64>()
    }
}

impl Decode<'_, Postgres> for PgTimeMicros {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        if !matches!(value.format(), PgValueFormat::Binary) {
            return Err("a timestamptz in text, which the store does not ask for".into());
        }
        let micros = <i64 as Decode<'_, Postgres>>::decode(value)?;
        if is_an_end(micros) {
            return Ok(Self(micros));
        }
        let unix = micros
            .checked_add(POSTGRES_EPOCH_MICROS)
            .ok_or("a timestamptz out of Unix microsecond range")?;
        Ok(Self(unix))
    }
}

/// A UTC calendar day bound to or read from a PostgreSQL `date` column (`Oid(1082)`),
/// encoded in PostgreSQL's binary wire format as signed 32-bit days since `2000-01-01`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PgDate(pub(crate) UtcDay);

impl Type<Postgres> for PgDate {
    fn type_info() -> PgTypeInfo {
        PgTypeInfo::with_oid(DATE)
    }
}

impl Encode<'_, Postgres> for PgDate {
    fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
        // Its midnight, not its month's window: a `date` of any year a day holds binds.
        let days = (self.0.midnight_millis()? - POSTGRES_EPOCH_MILLIS).div_euclid(MILLIS_A_DAY);
        let days = i32::try_from(days)?;
        <i32 as Encode<'_, Postgres>>::encode_by_ref(&days, buf)
    }

    fn size_hint(&self) -> usize {
        size_of::<i32>()
    }
}

impl Decode<'_, Postgres> for PgDate {
    fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
        if !matches!(value.format(), PgValueFormat::Binary) {
            let text = <&str as Decode<'_, Postgres>>::decode(value)?;
            return Ok(Self(text.parse()?));
        }
        let days = <i32 as Decode<'_, Postgres>>::decode(value)?;
        let millis = i64::from(days)
            .checked_mul(MILLIS_A_DAY)
            .and_then(|delta| delta.checked_add(POSTGRES_EPOCH_MILLIS))
            .ok_or("a date out of UtcDay's range")?;
        Ok(Self(UtcDay::of_millis(millis)?))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EARLIEST_MICROS, EARLIEST_MILLIS, LATEST_MICROS, LATEST_MILLIS, POSTGRES_EPOCH_MICROS,
        POSTGRES_EPOCH_MILLIS, holds, holds_micros,
    };

    #[test]
    fn the_ends_are_those_of_a_timestamptz() {
        // PostgreSQL's MIN_TIMESTAMP and END_TIMESTAMP (exclusive), in microseconds
        // since 2000: Julian day 0, and 1 January 294277.
        let min_timestamp: i64 = -211_813_488_000_000_000;
        let end_timestamp: i64 = 9_223_371_331_200_000_000;
        assert_eq!(
            EARLIEST_MILLIS,
            min_timestamp / 1000 + POSTGRES_EPOCH_MILLIS
        );
        assert_eq!(
            LATEST_MILLIS,
            end_timestamp / 1000 + POSTGRES_EPOCH_MILLIS - 1
        );
        assert!(holds(0) && holds(EARLIEST_MILLIS) && holds(LATEST_MILLIS));
        assert!(!holds(EARLIEST_MILLIS - 1) && !holds(LATEST_MILLIS + 1));
        assert!(holds(i64::MAX) && holds(i64::MIN), "infinity and -infinity");
        assert_eq!(EARLIEST_MICROS - POSTGRES_EPOCH_MICROS, min_timestamp);
        assert!(LATEST_MICROS - POSTGRES_EPOCH_MICROS < end_timestamp);
        assert!(holds_micros(0) && holds_micros(EARLIEST_MICROS) && holds_micros(LATEST_MICROS));
        assert!(!holds_micros(EARLIEST_MICROS - 1));
        assert!(holds_micros(i64::MAX) && holds_micros(i64::MIN));
    }
}

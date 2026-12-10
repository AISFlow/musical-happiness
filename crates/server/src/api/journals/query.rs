//! Query parsing for journal timeline listing (`GET .../entries`).

use fvoci_model::is_id;
use fvoci_model::journal::{
    JOURNAL_ENTRIES_DEFAULT_LIMIT, JOURNAL_ENTRIES_MAX_LIMIT, JournalEntryFilter,
    check_journal_tag_filter, is_valid_recorded_at,
};
use serde::Deserialize;

use crate::error::AppError;

/// Parsed query filters for listing a journal's timeline entries.
#[derive(Debug, Default)]
pub(crate) struct ParsedJournalQuery {
    pub(crate) before_recorded_at: Option<i64>,
    pub(crate) before_id: Option<String>,
    pub(crate) limit: u32,
    pub(crate) from: Option<i64>,
    pub(crate) to: Option<i64>,
    pub(crate) tag: Option<String>,
}

impl ParsedJournalQuery {
    pub(crate) fn as_filter(&self) -> JournalEntryFilter<'_> {
        JournalEntryFilter {
            before_recorded_at: self.before_recorded_at,
            before_id: self.before_id.as_deref(),
            limit: self.limit,
            from: self.from,
            to: self.to,
            tag: self.tag.as_deref(),
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct JournalEntriesQuery {
    pub(crate) before_recorded_at: String,
    pub(crate) before_id: String,
    pub(crate) limit: String,
    pub(crate) from: String,
    pub(crate) to: String,
    pub(crate) tag: String,
}

impl JournalEntriesQuery {
    pub(crate) fn parse(&self) -> Result<ParsedJournalQuery, AppError> {
        let before_recorded_at = parse_opt_timestamp(&self.before_recorded_at, "beforeRecordedAt")?;
        let before_id = if self.before_id.is_empty() {
            None
        } else if is_id(&self.before_id) {
            Some(self.before_id.clone())
        } else {
            return Err(
                AppError::bad_request("beforeId must be a valid entry identifier")
                    .with_parameter("beforeId"),
            );
        };
        if before_recorded_at.is_some() != before_id.is_some() {
            return Err(AppError::bad_request(
                "beforeRecordedAt and beforeId must be provided together",
            )
            .with_parameter(if before_recorded_at.is_none() {
                "beforeRecordedAt"
            } else {
                "beforeId"
            }));
        }
        let limit = if self.limit.is_empty() {
            JOURNAL_ENTRIES_DEFAULT_LIMIT
        } else {
            match self.limit.parse::<u32>() {
                Ok(n) if (1..=JOURNAL_ENTRIES_MAX_LIMIT).contains(&n) => n,
                _ => {
                    return Err(AppError::bad_request(format_args!(
                        "limit must be between 1 and {JOURNAL_ENTRIES_MAX_LIMIT}"
                    ))
                    .with_parameter("limit")
                    .with_limit(u64::from(JOURNAL_ENTRIES_MAX_LIMIT)));
                }
            }
        };
        let from = parse_opt_timestamp(&self.from, "from")?;
        let to = parse_opt_timestamp(&self.to, "to")?;
        if let (Some(f), Some(t)) = (from, to)
            && f > t
        {
            return Err(
                AppError::bad_request("`from` must be at or before `to`").with_parameter("from")
            );
        }
        let tag =
            if self.tag.is_empty() {
                None
            } else {
                Some(check_journal_tag_filter(&self.tag).map_err(|_| {
                    AppError::bad_request("invalid tag filter").with_parameter("tag")
                })?)
            };
        Ok(ParsedJournalQuery {
            before_recorded_at,
            before_id,
            limit,
            from,
            to,
            tag,
        })
    }
}

fn parse_opt_timestamp(raw: &str, name: &'static str) -> Result<Option<i64>, AppError> {
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<i64>() {
        Ok(ms) if is_valid_recorded_at(ms) => Ok(Some(ms)),
        _ => Err(AppError::bad_request(format_args!(
            "{name} must be a valid epoch millisecond timestamp"
        ))
        .with_parameter(name)),
    }
}

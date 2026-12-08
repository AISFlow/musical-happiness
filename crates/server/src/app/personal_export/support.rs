//! Per-user sliding-window rate limiter and UTF-8 NFC archive filename helper for PIPA
//! Article 35 self-service portable data exports.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use unicode_normalization::UnicodeNormalization as _;

use crate::error::{AppError, Reason};

/// Maximum self-service portable exports per user within [`EXPORT_RATE_WINDOW`].
const MAX_EXPORTS_PER_WINDOW: u32 = 5;

/// Sliding window for per-user portable export rate limiting (1 hour).
const EXPORT_RATE_WINDOW: Duration = Duration::from_hours(1);

/// Maximum distinct user entries tracked in [`PersonalExportLimiter`].
const MAX_TRACKED_USERS: usize = 50_000;

#[derive(Debug, Clone, Copy)]
struct UserExportCount {
    since: Instant,
    count: u32,
}

#[derive(Debug, Default)]
struct LimiterState {
    by_user: HashMap<String, UserExportCount>,
    order: VecDeque<String>,
}

/// Per-user rate limiter for self-service PIPA Article 35 portable ZIP exports.
#[derive(Debug, Default)]
pub(in crate::app) struct PersonalExportLimiter {
    state: Mutex<LimiterState>,
}

impl PersonalExportLimiter {
    /// Admits one export for `user_id` or returns `429 personal_export_rate_limited`.
    pub(in crate::app) fn take(&self, user_id: &str) -> Result<(), AppError> {
        let now = Instant::now();
        let mut guard = self.state.lock().expect("personal export limiter poisoned");
        let LimiterState { by_user, order } = &mut *guard;
        if let Some(entry) = by_user.get_mut(user_id) {
            let ends = entry.since + EXPORT_RATE_WINDOW;
            if ends <= now {
                *entry = UserExportCount {
                    since: now,
                    count: 1,
                };
                return Ok(());
            }
            if entry.count >= MAX_EXPORTS_PER_WINDOW {
                return Err(AppError::quota_reached(
                    "too many personal data export requests; try again later",
                    Reason::PersonalExportRateLimited,
                    ends - now,
                ));
            }
            entry.count = entry.count.saturating_add(1);
            return Ok(());
        }
        if by_user.len() >= MAX_TRACKED_USERS
            && let Some(oldest) = order.pop_front()
        {
            by_user.remove(&oldest);
        }
        by_user.insert(
            user_id.to_owned(),
            UserExportCount {
                since: now,
                count: 1,
            },
        );
        order.push_back(user_id.to_owned());
        Ok(())
    }
}

/// Deduplicates cleaned UTF-8 NFC archive path segments within a directory.
#[derive(Default)]
pub(super) struct UniqueNames {
    used: HashSet<String>,
}

impl UniqueNames {
    pub(super) fn claim(&mut self, raw: &str, fallback: &str) -> String {
        let base = clean_segment(raw, fallback);
        let key = base.to_lowercase();
        if self.used.insert(key) {
            return base;
        }
        for n in 2_u32.. {
            let candidate = format!("{base} ({n})");
            if self.used.insert(candidate.to_lowercase()) {
                return candidate;
            }
        }
        base
    }
}

fn clean_segment(raw: &str, fallback: &str) -> String {
    let nfc: String = raw.nfc().collect();
    let cleaned: String = nfc
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        trimmed.chars().take(80).collect()
    }
}

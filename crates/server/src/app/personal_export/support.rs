//! Per-user sliding-window rate limiter and UTF-8 NFC archive filename helper for PIPA
//! Article 35 self-service portable data exports.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fvoci_model::CleanFilename;
use unicode_segmentation::UnicodeSegmentation as _;

use crate::error::{AppError, Reason};

/// Maximum UTF-8 byte length of a cleaned path segment before `" (n)"` and `".md"`.
const MAX_SEGMENT_BYTES: usize = 120;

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
    /// Every name given, in lower case: two names that differ in case alone are one.
    used: HashSet<String>,
    /// For a name given more than once (in lower case), the number its next ` (n)` is
    /// tried from: every number below it is given already, so a directory of many files
    /// of one name looks at each number once, not at all of them for each file.
    next: HashMap<String, u32>,
    /// How many names were tried, for the test that counts them.
    #[cfg(test)]
    tried: u64,
}

impl UniqueNames {
    pub(super) fn claim(&mut self, raw: &str, fallback: &str) -> String {
        let base = clean_segment(raw, fallback);
        let key = base.to_lowercase();
        #[cfg(test)]
        {
            self.tried += 1;
        }
        if self.used.insert(key.clone()) {
            return base;
        }
        let next = self.next.entry(key).or_insert(2);
        loop {
            let candidate = format!("{base} ({next})");
            *next = next.saturating_add(1);
            #[cfg(test)]
            {
                self.tried += 1;
            }
            if self.used.insert(candidate.to_lowercase()) {
                return candidate;
            }
        }
    }
}

fn is_blank_or_dot(c: char) -> bool {
    c.is_whitespace() || c == '.'
}

fn clean_segment(raw: &str, fallback: &str) -> String {
    let Some(from_title) = CleanFilename::from_title(raw) else {
        return fallback.to_owned();
    };
    let trimmed = from_title.as_str().trim_matches(is_blank_or_dot);
    let Ok(pre) = CleanFilename::parse(trimmed) else {
        return fallback.to_owned();
    };
    let win = pre.windows_safe();
    let source = win.as_str().trim_matches(is_blank_or_dot);
    let mut kept = String::with_capacity(source.len().min(MAX_SEGMENT_BYTES));
    for grapheme in source.graphemes(true) {
        if kept.len() + grapheme.len() > MAX_SEGMENT_BYTES {
            break;
        }
        kept.push_str(grapheme);
    }
    if kept.is_empty() {
        for ch in source.chars() {
            if kept.len() + ch.len_utf8() > MAX_SEGMENT_BYTES {
                break;
            }
            kept.push(ch);
        }
    }
    match CleanFilename::parse(kept.trim_matches(is_blank_or_dot)) {
        Ok(seg) => seg.windows_safe().into_string(),
        Err(_) => fallback.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use fvoci_model::is_portable_path;

    use super::{MAX_SEGMENT_BYTES, UniqueNames, clean_segment};

    #[test]
    fn clean_segment_handles_reserved_names_dots_trailing_spaces_and_multibyte_utf8() {
        let a79_space = format!("{} x", "a".repeat(79));
        let a119_space = format!("{} x", "a".repeat(119));
        let emoji65 = "🎉".repeat(65);
        let cases = [
            ("CON", "board"),
            ("nul.txt", "untitled"),
            (". .", "board"),
            (a79_space.as_str(), "board"),
            (a119_space.as_str(), "board"),
            (emoji65.as_str(), "board"),
        ];
        for (raw, fallback) in cases {
            let seg = clean_segment(raw, fallback);
            assert!(
                seg.len() <= MAX_SEGMENT_BYTES,
                "segment exceeds {MAX_SEGMENT_BYTES} UTF-8 bytes for {raw:?}: len={}",
                seg.len()
            );
            assert!(
                is_portable_path(&seg),
                "segment not portable for {raw:?}: {seg:?}"
            );
            assert!(
                is_portable_path(&format!("{seg}.md")),
                "markdown segment not portable for {raw:?}: {seg:?}"
            );
        }
        assert_eq!(clean_segment("CON", "board"), "_CON", "CON escaped");
        assert_eq!(
            clean_segment("nul.txt", "untitled"),
            "_nul.txt",
            "nul.txt escaped"
        );
        assert_eq!(clean_segment(". .", "board"), "board", "dots fallback");
        assert_eq!(
            clean_segment(&emoji65, "board"),
            "🎉".repeat(30),
            "4-byte UTF-8 truncated to 120 bytes"
        );

        let mut names = UniqueNames::default();
        let first = names.claim("CON", "board");
        let second = names.claim("con", "board");
        assert_eq!(first, "_CON", "first claim");
        assert_eq!(
            second, "_con (2)",
            "second claim deduplicated case-insensitively"
        );
        assert!(
            is_portable_path(&format!("boards/{first}/{second}.md")),
            "deduplicated path portable"
        );
    }

    #[test]
    fn many_files_of_one_name_try_each_number_once() {
        let mut names = UniqueNames::default();
        let files = 4_000_u64;
        for _ in 0..files {
            names.claim("Daily", "untitled");
        }
        assert_eq!(
            names.tried,
            2 * files - 1,
            "a name, then one number for each file after the first"
        );
        assert_eq!(names.claim("Daily", "untitled"), "Daily (4001)");
    }

    #[test]
    fn a_title_that_reads_as_a_numbered_name_keeps_every_name_unique() {
        let mut names = UniqueNames::default();
        let given: Vec<String> = ["x", "x (2)", "X", "x", "x (2)", "x (3)"]
            .into_iter()
            .map(|title| names.claim(title, "untitled"))
            .collect();
        assert_eq!(
            given,
            ["x", "x (2)", "X (3)", "x (4)", "x (2) (2)", "x (3) (2)"],
            "the names as the directory gives them, one by one"
        );
    }
}

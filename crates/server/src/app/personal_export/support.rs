//! Per-user sliding-window rate limiter and UTF-8 NFC archive filename helper for PIPA
//! Article 35 self-service portable data exports, and what a test sets of a run.

use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(feature = "test-util")]
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[cfg(feature = "test-util")]
use fvoci_model::BlockType;
use fvoci_model::CleanFilename;
#[cfg(feature = "test-util")]
use tokio::sync::{Notify, oneshot};
use unicode_segmentation::UnicodeSegmentation as _;

use super::budget::ARCHIVE_BYTES;
use super::pages::EXPORT_RUN_TIME;
#[cfg(feature = "test-util")]
use crate::app::App;
#[cfg(feature = "test-util")]
use crate::app::export::{ArchivePause, ArchiveStep, Release};
use crate::error::{AppError, Reason};

/// Maximum UTF-8 byte length of a cleaned path segment before `" (n)"` and `".md"`.
const MAX_SEGMENT_BYTES: usize = 120;

/// Maximum self-service portable exports of the whole archive per user within
/// [`EXPORT_RATE_WINDOW`].
const MAX_EXPORTS_PER_WINDOW: u32 = 5;

/// Maximum parts of the archive (one a workspace) per user within
/// [`EXPORT_RATE_WINDOW`], counted apart from the whole archive: a member of more
/// workspaces than [`MAX_EXPORTS_PER_WINDOW`] downloads every part within the window.
const MAX_PARTS_PER_WINDOW: u32 = 30;

/// Sliding window for per-user portable export rate limiting (1 hour).
const EXPORT_RATE_WINDOW: Duration = Duration::from_hours(1);

/// Maximum entries (a user's count of one [`ExportKind`]) tracked in
/// [`PersonalExportLimiter`].
const MAX_TRACKED_USERS: usize = 50_000;

/// What a run of the member's own download writes, which the limiter counts apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::app) enum ExportKind {
    /// The whole archive: [`MAX_EXPORTS_PER_WINDOW`] an hour.
    Whole,
    /// The part of one workspace: [`MAX_PARTS_PER_WINDOW`] an hour.
    Part,
}

impl ExportKind {
    /// How many of this kind a user may take within [`EXPORT_RATE_WINDOW`].
    const fn allowed(self) -> u32 {
        match self {
            Self::Whole => MAX_EXPORTS_PER_WINDOW,
            Self::Part => MAX_PARTS_PER_WINDOW,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct UserExportCount {
    since: Instant,
    count: u32,
}

/// A user's count of one kind of export.
type CountKey = (String, ExportKind);

#[derive(Debug, Default)]
struct LimiterState {
    by_user: HashMap<CountKey, UserExportCount>,
    order: VecDeque<CountKey>,
}

/// An export the limiter counted for a user: given back if its run fails for another
/// reason than its time ([`PersonalExportLimiter::give_back`]).
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct Taken {
    /// When the window it was counted in began.
    since: Instant,
    /// What it was counted as.
    kind: ExportKind,
}

/// Per-user rate limiter for self-service PIPA Article 35 portable ZIP exports.
#[derive(Debug, Default)]
pub(in crate::app) struct PersonalExportLimiter {
    state: Mutex<LimiterState>,
    /// What a test sets in place of [`EXPORT_RUN_TIME`]
    /// (`App::set_personal_export_run_time`).
    #[cfg(feature = "test-util")]
    run_time: Mutex<Option<Duration>>,
    /// What a test sets in place of [`ARCHIVE_BYTES`]
    /// (`App::set_personal_export_archive_bytes`).
    #[cfg(feature = "test-util")]
    archive_bytes: Mutex<Option<u64>>,
    /// Where a test pauses the next run ([`App::pause_personal_export`]).
    #[cfg(feature = "test-util")]
    pause: Mutex<Option<ExportPause>>,
    /// Where a test pauses the next export's archive ([`App::pause_export_archive`]).
    #[cfg(feature = "test-util")]
    archive_pause: Mutex<Option<ArchivePause>>,
}

/// A run paused before a read: of the blocks of `kind` of the container
/// `container_id`, the `at`-th (from 1) of them; told when it gets there, and waiting to
/// go on.
#[cfg(feature = "test-util")]
#[derive(Debug)]
struct ExportPause {
    container_id: String,
    kind: BlockType,
    at: usize,
    /// How many of those reads were come to.
    seen: usize,
    waiting: Arc<Notify>,
    go: Arc<Notify>,
}

impl PersonalExportLimiter {
    /// How long a run of the download may take: [`EXPORT_RUN_TIME`], or what a test set.
    pub(in crate::app) fn run_time(&self) -> Duration {
        #[cfg(feature = "test-util")]
        if let Some(time) = *self
            .run_time
            .lock()
            .expect("the export run time is not poisoned")
        {
            return time;
        }
        EXPORT_RUN_TIME
    }

    /// What the entries of an archive may hold together: [`ARCHIVE_BYTES`], or what a
    /// test set.
    pub(in crate::app) fn archive_bytes(&self) -> u64 {
        #[cfg(feature = "test-util")]
        if let Some(bytes) = *self
            .archive_bytes
            .lock()
            .expect("the archive budget is not poisoned")
        {
            return bytes;
        }
        ARCHIVE_BYTES
    }

    /// The pause a test set for the next export's archive, taken by that export.
    #[cfg(feature = "test-util")]
    pub(in crate::app) fn take_archive_pause(&self) -> Option<ArchivePause> {
        self.archive_pause
            .lock()
            .expect("the archive pause is not poisoned")
            .take()
    }

    /// Before a read of the blocks of `kind` of the container `container_id`: waits there
    /// if a test paused the run at it.
    #[cfg(feature = "test-util")]
    pub(in crate::app) async fn before_read(&self, container_id: &str, kind: BlockType) {
        let paused = {
            let mut pause = self.pause.lock().expect("the export pause is not poisoned");
            let here = pause.as_mut().is_some_and(|pause| {
                let read = pause.container_id == container_id && pause.kind == kind;
                if read {
                    pause.seen += 1;
                }
                read && pause.seen == pause.at
            });
            if here { pause.take() } else { None }
        };
        if let Some(pause) = paused {
            pause.waiting.notify_one();
            pause.go.notified().await;
        }
    }

    /// Gives back the export `taken` for `user_id`, of a run that failed for another
    /// reason than its time (its session ended, the workspace is not the caller's, the
    /// server failed): it is not counted against them. A run given up at its time is
    /// not given back, as it held one of the server's export slots all that time.
    /// Nothing if the window it was counted in is over.
    pub(in crate::app) fn give_back(&self, user_id: &str, taken: Taken) {
        let mut guard = self.state.lock().expect("personal export limiter poisoned");
        if let Some(entry) = guard.by_user.get_mut(&(user_id.to_owned(), taken.kind))
            && entry.since == taken.since
        {
            entry.count = entry.count.saturating_sub(1);
        }
    }

    /// Admits one export of `kind` for `user_id` or returns `429
    /// personal_export_rate_limited`: the whole archive and its parts are counted apart.
    pub(in crate::app) fn take(&self, user_id: &str, kind: ExportKind) -> Result<Taken, AppError> {
        let now = Instant::now();
        let mut guard = self.state.lock().expect("personal export limiter poisoned");
        let LimiterState { by_user, order } = &mut *guard;
        let key = (user_id.to_owned(), kind);
        if let Some(entry) = by_user.get_mut(&key) {
            let ends = entry.since + EXPORT_RATE_WINDOW;
            if ends <= now {
                *entry = UserExportCount {
                    since: now,
                    count: 1,
                };
                return Ok(Taken { since: now, kind });
            }
            if entry.count >= kind.allowed() {
                return Err(AppError::quota_reached(
                    "too many personal data export requests; try again later",
                    Reason::PersonalExportRateLimited,
                    ends - now,
                ));
            }
            entry.count = entry.count.saturating_add(1);
            return Ok(Taken {
                since: entry.since,
                kind,
            });
        }
        if by_user.len() >= MAX_TRACKED_USERS
            && let Some(oldest) = order.pop_front()
        {
            by_user.remove(&oldest);
        }
        by_user.insert(
            key.clone(),
            UserExportCount {
                since: now,
                count: 1,
            },
        );
        order.push_back(key);
        Ok(Taken { since: now, kind })
    }
}

#[cfg(feature = "test-util")]
impl App {
    /// Sets how long a run of the member's own download may take, in place of
    /// [`EXPORT_RUN_TIME`]: for the tests of a run that is given up.
    #[doc(hidden)]
    pub fn set_personal_export_run_time(&self, time: Duration) {
        *self
            .personal_exports()
            .run_time
            .lock()
            .expect("the export run time is not poisoned") = Some(time);
    }

    /// Sets what the entries of the member's own download may hold together, in place
    /// of [`ARCHIVE_BYTES`]: for the tests of an archive too large to send at once.
    #[doc(hidden)]
    pub fn set_personal_export_archive_bytes(&self, bytes: u64) {
        *self
            .personal_exports()
            .archive_bytes
            .lock()
            .expect("the archive budget is not poisoned") = Some(bytes);
    }

    /// Pauses the next export's archive, the member's own download's or a container's,
    /// at the step `at`, on the step's thread: the first is told when it gets there, and
    /// the step goes on as the second says. For the tests of an export cut off while its
    /// archive is made, written or opened again.
    #[doc(hidden)]
    #[must_use]
    pub fn pause_export_archive(
        &self,
        at: ArchiveStep,
    ) -> (oneshot::Receiver<()>, oneshot::Sender<Release>) {
        let (reached, reached_rx) = oneshot::channel();
        let (go_tx, go) = oneshot::channel();
        *self
            .personal_exports()
            .archive_pause
            .lock()
            .expect("the archive pause is not poisoned") = Some(ArchivePause { at, reached, go });
        (reached_rx, go_tx)
    }

    /// Pauses the next run of the member's own download before its `at`-th read (from
    /// 1) of the blocks of `kind` of the container `container_id`, until the second is
    /// notified; the first is notified when it gets there. A page read again once what
    /// was typed in it is stored counts as a read too. For the tests of what changes
    /// meanwhile.
    #[doc(hidden)]
    #[must_use]
    pub fn pause_personal_export(
        &self,
        container_id: &str,
        kind: BlockType,
        at: usize,
    ) -> (Arc<Notify>, Arc<Notify>) {
        let (waiting, go) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        *self
            .personal_exports()
            .pause
            .lock()
            .expect("the export pause is not poisoned") = Some(ExportPause {
            container_id: container_id.to_owned(),
            kind,
            at,
            seen: 0,
            waiting: Arc::clone(&waiting),
            go: Arc::clone(&go),
        });
        (waiting, go)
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

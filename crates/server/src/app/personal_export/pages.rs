//! A container's blocks of one type, read a page at a time for the member's own
//! download, so that what it holds at once is one page however many there are and
//! whatever they weigh; and the run of the download they are read for, which is given
//! up past its time and looks before every read whether the member still reads the
//! container.

use std::time::{Duration, Instant};

use fvoci_model::{Block, BlockType};
use fvoci_store::personal_export::BlockPage;

use crate::app::App;
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// How many blocks a page holds at most.
pub(super) const BLOCK_EXPORT_PAGE_SIZE: i64 = 200;

/// How many blocks the first page of a container looks at: the pages look at twice as
/// many each time their bodies fit, up to [`BLOCK_EXPORT_PAGE_SIZE`] ([`next_look`]).
const FIRST_LOOK: i64 = 16;

/// What the bodies of a page weigh together at most as JSON text, past its first block
/// (which is read whatever it weighs): a body may weigh up to 8 MiB
/// ([`fvoci_model::BODY_MAX_BYTES`]), so that a page of them by number alone could weigh
/// 1.6 GiB.
pub(super) const BLOCK_EXPORT_PAGE_BYTES: i64 = 8 * 1024 * 1024;

/// How long one run of the download may take to write its archive: it holds the
/// member's export and one of the server's while it writes, and gives both back when it
/// is given up.
pub(super) const EXPORT_RUN_TIME: Duration = Duration::from_mins(10);

/// One run of the member's own download: whom it is for, and when it is given up.
#[derive(Debug)]
pub(super) struct Run<'a> {
    user_id: &'a str,
    deadline: Instant,
}

impl<'a> Run<'a> {
    /// A run for `user_id` that starts now and may take [`EXPORT_RUN_TIME`] (or what a
    /// test sets in its place).
    pub(super) fn start(app: &App, user_id: &'a str) -> Self {
        Self {
            user_id,
            deadline: Instant::now() + app.personal_exports().run_time(),
        }
    }

    /// Whom the download is for.
    pub(super) fn user_id(&self) -> &'a str {
        self.user_id
    }

    /// `work` as the run does it: given up wherever it waits once the run is past its
    /// time, so that no read, write or wait of the run holds its slots longer.
    ///
    /// # Errors
    ///
    /// Returns 503 (`personal_export_too_long`) past the run's time, and what `work`
    /// returns.
    pub(super) async fn bounded<T>(
        &self,
        work: impl Future<Output = Result<T, AppError>>,
    ) -> Result<T, AppError> {
        tokio::time::timeout_at(tokio::time::Instant::from_std(self.deadline), work)
            .await
            .map_err(|_elapsed| too_long())?
    }

    /// Checks that the run is still within its time.
    ///
    /// # Errors
    ///
    /// Returns 503 (`personal_export_too_long`) once it is not: nothing is sent, and the
    /// archive written so far is removed.
    pub(super) fn in_time(&self) -> Result<(), AppError> {
        if Instant::now() < self.deadline {
            Ok(())
        } else {
            Err(too_long())
        }
    }

    /// Whether the member still reads the container `container_id` through `app` (its
    /// organization), as a route that names it would decide: asked before each read of
    /// it, so that a container they stop reading, or that goes to the trash, while the
    /// run writes is read no further. The containers were listed when the run began.
    ///
    /// # Errors
    ///
    /// Returns 503 once the run is past its time ([`Run::in_time`]), and the store's
    /// error if who may read the container cannot be read.
    pub(super) async fn still_reads(
        &self,
        app: &App,
        container_id: &str,
    ) -> Result<bool, AppError> {
        self.in_time()?;
        let reached = app.reach(self.user_id, container_id).await?;
        Ok(reached.grant().allows(ContainerPermission::View))
    }
}

/// The error of a run past its time.
fn too_long() -> AppError {
    AppError::service_unavailable("the archive took longer to write than an export may take")
        .with_reason(Reason::PersonalExportTooLong)
}

/// What the bodies of a page weighed against its budget.
#[derive(Debug, Clone, Copy)]
enum Weighed {
    /// Every block it looked at fit.
    Fit,
    /// Their weight cut it short after `kept` of them.
    Cut { kept: usize },
}

impl Weighed {
    fn of(page: &BlockPage) -> Self {
        if page.cut {
            Self::Cut {
                kept: page.blocks.len(),
            }
        } else {
            Self::Fit
        }
    }
}

/// How many blocks the page after one that looked at `looked` looks at. Twice what it
/// kept if their weight cut it short: every block a page looks at is weighed, so that a
/// container of heavy bodies would otherwise weigh 200 to keep one or two, page after
/// page. Twice what it looked at if not, up to [`BLOCK_EXPORT_PAGE_SIZE`].
fn next_look(looked: i64, weighed: Weighed) -> i64 {
    let next = match weighed {
        Weighed::Cut { kept } => {
            i64::try_from(kept).map_or(BLOCK_EXPORT_PAGE_SIZE, |kept| kept.saturating_mul(2))
        }
        Weighed::Fit => looked.saturating_mul(2),
    };
    next.clamp(1, BLOCK_EXPORT_PAGE_SIZE)
}

/// The live blocks of `kind` of one container in the order they were made
/// (`created_at`, then `id`), a page at a time: at most [`BLOCK_EXPORT_PAGE_SIZE`] (as
/// many as [`next_look`] says to look at), and past the first only as many as weigh
/// [`BLOCK_EXPORT_PAGE_BYTES`] together. The pages end where the member stops reading
/// the container ([`Run::still_reads`]).
#[derive(Debug)]
pub(super) struct BlockPages<'a> {
    run: &'a Run<'a>,
    container_id: &'a str,
    kind: BlockType,
    /// The last block of the page before, where the next page starts after it.
    after: Option<(i64, String)>,
    /// How many blocks the next page looks at.
    look: i64,
    /// Whether the page before was the last one.
    done: bool,
}

impl<'a> BlockPages<'a> {
    pub(super) fn new(run: &'a Run<'a>, container_id: &'a str, kind: BlockType) -> Self {
        Self {
            run,
            container_id,
            kind,
            after: None,
            look: FIRST_LOOK,
            done: false,
        }
    }

    /// The next page, read through `app` (the organization of the container), or none
    /// after the last and once the member no longer reads the container.
    ///
    /// # Errors
    ///
    /// Returns 503 once the run is past its time, and the store's error.
    pub(super) async fn next(&mut self, app: &App) -> Result<Option<Vec<Block>>, AppError> {
        if self.done {
            return Ok(None);
        }
        #[cfg(feature = "test-util")]
        app.personal_exports()
            .before_read(self.container_id, self.kind)
            .await;
        if !self.run.still_reads(app, self.container_id).await? {
            self.done = true;
            return Ok(None);
        }
        let after = self.after.as_ref().map(|(at, id)| (*at, id.as_str()));
        let page = app
            .store()
            .blocks_for_container_page(
                self.container_id,
                self.kind,
                after,
                self.look,
                BLOCK_EXPORT_PAGE_BYTES,
            )
            .await?;
        self.done = !page.more;
        self.look = next_look(self.look, Weighed::of(&page));
        let Some(last) = page.blocks.last() else {
            return Ok(None);
        };
        self.after = Some((last.created_at, last.id.clone()));
        Ok(Some(page.blocks))
    }
}

#[cfg(test)]
mod tests {
    use super::{BLOCK_EXPORT_PAGE_SIZE, FIRST_LOOK, Weighed, next_look};

    /// How many bodies the pages weigh to read `blocks` blocks of which a page keeps
    /// `fit` at most for their weight.
    fn weighed(blocks: i64, fit: i64) -> i64 {
        let (mut left, mut look, mut weighed) = (blocks, FIRST_LOOK, 0);
        while left > 0 {
            let looked = look.min(left);
            let kept = looked.min(fit);
            weighed += looked;
            left -= kept;
            let weighed = if kept < looked {
                Weighed::Cut {
                    kept: usize::try_from(kept).expect("a count"),
                }
            } else {
                Weighed::Fit
            };
            look = next_look(look, weighed);
        }
        weighed
    }

    #[test]
    fn heavy_bodies_are_weighed_a_few_at_a_time() {
        assert_eq!(
            next_look(16, Weighed::Cut { kept: 1 }),
            2,
            "twice what was kept"
        );
        assert_eq!(
            next_look(2, Weighed::Cut { kept: 1 }),
            2,
            "and no fewer than that"
        );
        assert_eq!(next_look(200, Weighed::Cut { kept: 60 }), 120);
        assert!(
            weighed(200, 1) <= FIRST_LOOK + 2 * 200,
            "200 bodies of which one fits a page weigh {} in all",
            weighed(200, 1)
        );
        assert!(weighed(1_000, 3) <= FIRST_LOOK + 3 * 1_000);
    }

    #[test]
    fn light_bodies_are_read_as_many_as_a_page_holds() {
        assert_eq!(next_look(16, Weighed::Fit), 32, "twice as many");
        assert_eq!(
            next_look(BLOCK_EXPORT_PAGE_SIZE, Weighed::Fit),
            BLOCK_EXPORT_PAGE_SIZE,
            "up to a page"
        );
        assert_eq!(weighed(40_000, i64::MAX), 40_000, "each block weighed once");
    }
}

//! A container's blocks of one type, read a page at a time for the member's own
//! download, so that what it holds at once is one page however many there are and
//! whatever they weigh; and the run of the download they are read for, which looks
//! before every read whether the member still reads the container and whether the run
//! is still within its time.

use std::time::{Duration, Instant};

use fvoci_model::{Block, BlockType};

use crate::app::App;
use crate::error::{AppError, Reason};
use crate::permissions::ContainerPermission;

/// How many blocks a page holds at most.
pub(super) const BLOCK_EXPORT_PAGE_SIZE: i64 = 200;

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
            Err(AppError::service_unavailable(
                "the archive took longer to write than an export may take",
            )
            .with_reason(Reason::PersonalExportTooLong))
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

/// The live blocks of `kind` of one container in the order they were made
/// (`created_at`, then `id`), a page at a time: at most [`BLOCK_EXPORT_PAGE_SIZE`], and
/// past the first only as many as weigh [`BLOCK_EXPORT_PAGE_BYTES`] together. The pages
/// end where the member stops reading the container ([`Run::still_reads`]).
#[derive(Debug)]
pub(super) struct BlockPages<'a> {
    run: &'a Run<'a>,
    container_id: &'a str,
    kind: BlockType,
    /// The last block of the page before, where the next page starts after it.
    after: Option<(i64, String)>,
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
                BLOCK_EXPORT_PAGE_SIZE,
                BLOCK_EXPORT_PAGE_BYTES,
            )
            .await?;
        self.done = !page.more;
        let Some(last) = page.blocks.last() else {
            return Ok(None);
        };
        self.after = Some((last.created_at, last.id.clone()));
        Ok(Some(page.blocks))
    }
}

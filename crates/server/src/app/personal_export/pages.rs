//! The blocks of one type that the member wrote in a container, read a page at a time
//! for their own download, so that what it holds of them at once is one page however
//! many there are and whatever they weigh; and the run of the download they are read
//! for, which is given up past its time and looks before every read whether the session
//! it was asked in still lets the member in, whether the container is still live and
//! whether they still read it ([`Run::holds`]). Of a container they no longer read,
//! only the blocks they wrote last as well are given, as they stored them: every byte
//! of those they saw at their own last write. The others are counted, and left out.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::{Block, BlockType, Session};
use fvoci_store::personal_export::{BlockPage, MadeAt, OwnBlocks};

use super::Space;
use super::frame::Frame;
use crate::app::App;
use crate::app::sso::Asker;
use crate::auth::now_millis;
use crate::error::{AppError, Reason};

/// How many blocks a page holds at most.
pub(super) const BLOCK_EXPORT_PAGE_SIZE: i64 = 200;

/// How many blocks the first page of a container looks at: the pages look at twice as
/// many each time their bodies fit, up to [`BLOCK_EXPORT_PAGE_SIZE`] ([`next_look`]).
pub(super) const FIRST_LOOK: i64 = 16;

/// What the bodies of a page weigh together at most, past its first block (which is read
/// whatever it weighs): a body may weigh up to 8 MiB ([`fvoci_model::BODY_MAX_BYTES`]),
/// so that a page of them by number alone could weigh 1.6 GiB. It counts their JSON
/// text, as the store weighs them; held as JSON values, they take some times more.
pub(super) const BLOCK_EXPORT_PAGE_BYTES: i64 = 8 * 1024 * 1024;

/// How long one run of the download may take to write its archive: it holds the
/// member's export and one of the server's while it writes, and gives both back when it
/// is given up.
pub(super) const EXPORT_RUN_TIME: Duration = Duration::from_mins(10);

/// One run of the member's own download: the session it was asked in, and when it is
/// given up.
#[derive(Debug)]
pub(super) struct Run<'a> {
    session: &'a Session,
    deadline: Instant,
    /// How many blocks the member wrote that the run left out, as another wrote them
    /// last in a container the member no longer reads.
    left_out: AtomicU64,
}

impl<'a> Run<'a> {
    /// A run asked in `session` that starts now and may take [`EXPORT_RUN_TIME`] (or
    /// what a test sets in its place).
    pub(super) fn start(app: &App, session: &'a Session) -> Self {
        Self {
            session,
            deadline: Instant::now() + app.personal_exports().run_time(),
            left_out: AtomicU64::new(0),
        }
    }

    /// How many blocks the member wrote that the run left out because another wrote
    /// them last, in containers the member no longer reads: counted, never named.
    pub(super) fn left_out(&self) -> u64 {
        self.left_out.load(Ordering::Relaxed)
    }

    /// Counts `blocks` more of the member's that the run left out because another wrote
    /// them last.
    pub(super) fn leave_out(&self, blocks: u64) {
        self.left_out.fetch_add(blocks, Ordering::Relaxed);
    }

    /// Whom the download is for.
    pub(super) fn user_id(&self) -> &'a str {
        &self.session.user_id
    }

    /// The session the download was asked in.
    pub(super) fn session(&self) -> &'a Session {
        self.session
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

    /// Whether the session the run was asked in still lets the member into the
    /// workspace `workspace_id`, as a route of it would decide: asked before each read,
    /// so that a session that ends while the run writes (signed out, revoked, its
    /// account deactivated) or that the workspace's organization no longer takes (it
    /// came to take only sessions made through its provider) stops the run, and a
    /// workspace the member left is read no further.
    ///
    /// # Errors
    ///
    /// Returns 503 once the run is past its time ([`Run::in_time`]); 401 once the
    /// session has ended, and the 401 of [`App::enter_workspace_as`] (`sso_required`,
    /// `password_sign_in_required`) once it does not open the workspace: nothing is
    /// sent, and the archive written so far is removed. And the store's error.
    pub(super) async fn lets_in(&self, app: &App, workspace_id: &str) -> Result<bool, AppError> {
        self.in_time()?;
        let now = now_millis();
        let idle_since = now.saturating_sub(app.config().session_idle_millis());
        if !app
            .store()
            .session_is_live(&self.session.id, now, idle_since)
            .await?
        {
            return Err(AppError::unauthorized("the session ended"));
        }
        let entered = app
            .enter_workspace_as(Asker::from(self.session), workspace_id)
            .await?;
        Ok(entered.is_some())
    }

    /// What the member holds now of the container `container_id` of the workspace
    /// `workspace_id`, through `app` (its organization): none once the session no
    /// longer lets them in there ([`Run::lets_in`]) or the container is no longer live,
    /// and otherwise its frame, shown while they read it ([`App::frame_for`]). Asked
    /// before each read of it, so that a container that goes to the trash while the run
    /// writes is read no further, and one they are shut out of is read from then on as
    /// one they no longer read. The containers were listed when the run began.
    ///
    /// # Errors
    ///
    /// The errors of [`Run::lets_in`], and the store's error.
    pub(super) async fn holds(
        &self,
        app: &App,
        workspace_id: &str,
        container_id: &str,
    ) -> Result<Option<Frame>, AppError> {
        if !self.lets_in(app, workspace_id).await?
            || !app
                .store()
                .container_is_live(container_id, workspace_id)
                .await?
        {
            return Ok(None);
        }
        Ok(Some(app.frame_for(self.user_id(), container_id).await?))
    }

    /// Whether the member holds the container `container_id` of the workspace
    /// `workspace_id` in the trash now, through `app` (its organization): the session
    /// still lets them in there ([`Run::lets_in`]) and the container is still in the
    /// trash, neither brought back nor removed from it for good. Asked before each read
    /// of what they wrote of it, as [`Run::holds`] is of a live one.
    ///
    /// # Errors
    ///
    /// The errors of [`Run::lets_in`], and the store's error.
    pub(super) async fn holds_in_trash(
        &self,
        app: &App,
        workspace_id: &str,
        container_id: &str,
    ) -> Result<bool, AppError> {
        Ok(self.lets_in(app, workspace_id).await?
            && app
                .store()
                .container_is_in_trash(container_id, workspace_id)
                .await?)
    }
}

/// The page `again`, read once what was typed in the blocks of the page `first` was
/// stored, kept to the blocks of `first`, as the store holds them now. A body that
/// shrank, or a block made between the reads, lets `again` hold a block past those
/// of `first`, whose typing was not stored: it is left to the next page, which stores
/// it first.
fn within(first: &BlockPage, mut again: BlockPage) -> BlockPage {
    let stored: HashSet<&str> = first.blocks.iter().map(|block| block.id.as_str()).collect();
    let read = again.blocks.len();
    again
        .blocks
        .retain(|block| stored.contains(block.id.as_str()));
    if again.blocks.len() < read {
        again.more = true;
    }
    again
}

/// The error of a run past its time.
fn too_long() -> AppError {
    AppError::service_unavailable("the archive took longer to write than an export may take")
        .with_reason(Reason::PersonalExportTooLong)
}

/// What the bodies of a page weighed against its budget.
#[derive(Debug, Clone, Copy)]
pub(super) enum Weighed {
    /// Every block it looked at fit.
    Fit,
    /// Their weight cut it short after `kept` of them.
    Cut { kept: usize },
}

impl Weighed {
    /// Builds a [`Weighed`] verdict from `kept_if_cut`: `Some(kept)` when the page's
    /// byte budget cut it short after `kept` blocks, `None` when every looked-at block fit.
    pub(super) const fn from_cut(kept_if_cut: Option<usize>) -> Self {
        match kept_if_cut {
            Some(kept) => Self::Cut { kept },
            None => Self::Fit,
        }
    }
}

/// How many blocks the page after one that looked at `looked` looks at. Twice what it
/// kept if their weight cut it short: every block a page looks at is weighed, so that a
/// container of heavy bodies would otherwise weigh 200 to keep one or two, page after
/// page. Twice what it looked at if not, up to [`BLOCK_EXPORT_PAGE_SIZE`].
pub(super) fn next_look(looked: i64, weighed: Weighed) -> i64 {
    let next = match weighed {
        Weighed::Cut { kept } => {
            i64::try_from(kept).map_or(BLOCK_EXPORT_PAGE_SIZE, |kept| kept.saturating_mul(2))
        }
        Weighed::Fit => looked.saturating_mul(2),
    };
    next.clamp(1, BLOCK_EXPORT_PAGE_SIZE)
}

/// What was written of one container, and whether it was written whole: not if it went
/// to the trash, or the member's session stopped letting them in, while it was written.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Written<T> {
    pub(super) count: T,
    pub(super) whole: bool,
}

impl<T> Written<T> {
    /// `files` files written of the same container, as whole as it was.
    pub(super) fn files(&self, files: u64) -> Written<u64> {
        Written {
            count: files,
            whole: self.whole,
        }
    }
}

/// Where the pages of a container are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// More may come.
    On,
    /// The last was read.
    Read,
    /// The container stopped being held before the last ([`Run::holds`]).
    Stopped,
}

/// The live blocks of `kind` of one container that the member wrote, in the order they
/// were made (`created_at`, then `id`), a page at a time: at most
/// [`BLOCK_EXPORT_PAGE_SIZE`] (as many as [`next_look`] says to look at), and past the
/// first only as many as weigh [`BLOCK_EXPORT_PAGE_BYTES`] together. While the member
/// reads the container, what their writers typed and the store does not hold yet is
/// stored before a page is given, a page at a time; once they no longer read it, only
/// the blocks they wrote last too are given, as stored, and the others are counted in
/// the run ([`Run::left_out`]). The pages end where the container stops being held
/// ([`Run::holds`]).
#[derive(Debug)]
pub(super) struct BlockPages<'a> {
    space: Space<'a>,
    container_id: &'a str,
    kind: BlockType,
    /// The last block of the page before, where the next page starts after it.
    after: Option<MadeAt>,
    /// How many blocks the next page looks at.
    look: i64,
    reading: Reading,
    /// The places among their trip's days of the days of the page given last, by
    /// identifier, counted as that page was read.
    day_places: HashMap<String, u32>,
    /// The container's frame as the member held it at the last read, one for the
    /// whole of its writing: its pages of every kind and its comments narrow it in
    /// turn, so that once withheld it stays withheld for all that comes after.
    frame: &'a mut Frame,
}

impl<'a> BlockPages<'a> {
    /// The pages of the blocks of `kind` of the container `container_id` of the
    /// workspace `space`, read with the container's `frame` as its writing held it so
    /// far, which they narrow.
    pub(super) fn new(
        space: Space<'a>,
        container_id: &'a str,
        kind: BlockType,
        frame: &'a mut Frame,
    ) -> Self {
        Self {
            space,
            container_id,
            kind,
            after: None,
            look: FIRST_LOOK,
            reading: Reading::On,
            day_places: HashMap::new(),
            frame,
        }
    }

    /// Whether the container stopped being held before its last page: what was read of
    /// it is not all of it.
    pub(super) fn stopped(&self) -> bool {
        self.reading == Reading::Stopped
    }

    /// `count` written of the container whose pages these are, whole unless it stopped
    /// being held.
    pub(super) fn written<T>(&self, count: T) -> Written<T> {
        Written {
            count,
            whole: !self.stopped(),
        }
    }

    /// The place among its trip's days of `block`, a day of the page given last, as the
    /// statement that read the page counted it; 0 for a block that is no day.
    pub(super) fn day_place(&self, block: &Block) -> u32 {
        self.day_places.get(&block.id).copied().unwrap_or_default()
    }

    /// The next page, read through `app` (the organization of the container), or none
    /// after the last and once the container is no longer held.
    ///
    /// # Errors
    ///
    /// The errors of [`Run::holds`], of storing what was typed, and the store's.
    pub(super) async fn next(&mut self, app: &App) -> Result<Option<Vec<Block>>, AppError> {
        if self.reading != Reading::On {
            return Ok(None);
        }
        let run = self.space.run;
        let page = loop {
            #[cfg(feature = "test-util")]
            app.personal_exports()
                .before_read(self.container_id, self.kind)
                .await;
            if self.frame_now(app).await?.is_none() {
                return Ok(None);
            }
            let page = self.read(app).await?;
            if *self.frame == Frame::Shown
                && BlockType::WITH_ROOM.contains(&self.kind)
                && store_typed(app, &page.blocks).await?
            {
                let again = self.read_again(app, &page).await?;
                // Every block of the first read went meanwhile, and blocks past them
                // are left: read on from the same place, storing theirs first.
                if again.blocks.is_empty() && again.more {
                    continue;
                }
                break again;
            }
            break page;
        };
        if !page.more {
            self.reading = Reading::Read;
        }
        self.look = next_look(
            self.look,
            Weighed::from_cut(page.cut.then_some(page.blocks.len())),
        );
        let Some(last) = page.blocks.last() else {
            return Ok(None);
        };
        let after = page
            .made_at(last)
            .ok_or_else(|| AppError::internal("a block of the page has no place in it"))?;
        self.after = Some(after);
        let BlockPage {
            mut blocks,
            day_places,
            ..
        } = page;
        self.day_places = day_places;
        if *self.frame == Frame::Withheld {
            let read = blocks.len();
            blocks.retain(|block| block.modified_by == run.user_id());
            let left = u64::try_from(read - blocks.len()).map_err(AppError::internal)?;
            run.leave_out(left);
        }
        Ok(Some(blocks))
    }

    /// The container's frame as the member holds it now, asked again
    /// ([`Run::holds`]): what a file written after the last page, a course's
    /// `course.json` or a trip's `trip.json`, may show of it. None, and the pages
    /// stopped, once it is no longer held.
    ///
    /// # Errors
    ///
    /// The errors of [`Run::holds`].
    pub(super) async fn frame_now(&mut self, app: &App) -> Result<Option<Frame>, AppError> {
        let run = self.space.run;
        let Some(now) = run
            .holds(app, self.space.reader.workspace_id, self.container_id)
            .await?
        else {
            self.reading = Reading::Stopped;
            return Ok(None);
        };
        *self.frame = self.frame.narrowed(now);
        Ok(Some(*self.frame))
    }

    /// The container's frame as the last read found it, not asked again.
    pub(super) fn frame(&self) -> Frame {
        *self.frame
    }

    /// The page `first` again, once what was typed in its blocks is stored
    /// ([`within`]).
    async fn read_again(&self, app: &App, first: &BlockPage) -> Result<BlockPage, AppError> {
        #[cfg(feature = "test-util")]
        app.personal_exports()
            .before_read(self.container_id, self.kind)
            .await;
        Ok(within(first, self.read(app).await?))
    }

    /// The page after the one before, as the store holds it now.
    async fn read(&self, app: &App) -> Result<BlockPage, AppError> {
        let blocks = OwnBlocks {
            container_id: self.container_id,
            block_type: self.kind,
            written_by: self.space.run.user_id(),
        };
        Ok(app
            .store()
            .blocks_for_container_page(
                blocks,
                self.after.as_ref(),
                self.look,
                BLOCK_EXPORT_PAGE_BYTES,
            )
            .await?)
    }
}

/// Stores what the writers of `blocks` typed that the store does not hold yet; whether
/// there was any, so that the page is read again.
async fn store_typed(app: &App, blocks: &[Block]) -> Result<bool, AppError> {
    let ids: Vec<String> = blocks.iter().map(|block| block.id.clone()).collect();
    app.collab().write_bodies(app, &ids).await
}

#[cfg(test)]
mod tests;

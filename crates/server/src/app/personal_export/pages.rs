//! The blocks of one type that the member wrote in a container, read a page at a time
//! for their own download, so that what it holds of them at once is one page however
//! many there are and whatever they weigh; and the run of the download they are read
//! for, which is given up past its time and looks before every read whether the session
//! it was asked in still lets the member in, whether the container is still live and
//! whether they still read it ([`Run::holds`]). Of a container they no longer read,
//! only the blocks they wrote last as well are given, as they stored them: every byte
//! of those they saw at their own last write. The others are counted, and left out.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fvoci_model::{Block, BlockType, Session};
use fvoci_store::personal_export::{BlockPage, OwnBlocks};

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
const FIRST_LOOK: i64 = 16;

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
    after: Option<(i64, String)>,
    /// How many blocks the next page looks at.
    look: i64,
    reading: Reading,
    /// The container's frame as the member held it at the last read: once withheld,
    /// withheld for the pages after.
    frame: Frame,
}

impl<'a> BlockPages<'a> {
    /// The pages of the blocks of `kind` of the container `container_id` of the
    /// workspace `space`.
    pub(super) fn new(space: Space<'a>, container_id: &'a str, kind: BlockType) -> Self {
        Self {
            space,
            container_id,
            kind,
            after: None,
            look: FIRST_LOOK,
            reading: Reading::On,
            frame: Frame::Shown,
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
        #[cfg(feature = "test-util")]
        app.personal_exports()
            .before_read(self.container_id, self.kind)
            .await;
        let run = self.space.run;
        let Some(now) = run
            .holds(app, self.space.reader.workspace_id, self.container_id)
            .await?
        else {
            self.reading = Reading::Stopped;
            return Ok(None);
        };
        self.frame = self.frame.narrowed(now);
        let mut page = self.read(app).await?;
        if self.frame == Frame::Shown
            && BlockType::WITH_ROOM.contains(&self.kind)
            && store_typed(app, &page.blocks).await?
        {
            page = self.read_again(app, &page).await?;
        }
        if !page.more {
            self.reading = Reading::Read;
        }
        self.look = next_look(self.look, Weighed::of(&page));
        let Some(last) = page.blocks.last() else {
            return Ok(None);
        };
        self.after = Some((last.created_at, last.id.clone()));
        let mut blocks = page.blocks;
        if self.frame == Frame::Withheld {
            let read = blocks.len();
            blocks.retain(|block| block.modified_by == run.user_id());
            let left = u64::try_from(read - blocks.len()).map_err(AppError::internal)?;
            run.left_out.fetch_add(left, Ordering::Relaxed);
        }
        Ok(Some(blocks))
    }

    /// The page `first` again, once what was typed in its blocks is stored
    /// ([`within`]).
    async fn read_again(&self, app: &App, first: &BlockPage) -> Result<BlockPage, AppError> {
        Ok(within(first, self.read(app).await?))
    }

    /// The page after the one before, as the store holds it now.
    async fn read(&self, app: &App) -> Result<BlockPage, AppError> {
        let after = self.after.as_ref().map(|(at, id)| (*at, id.as_str()));
        let blocks = OwnBlocks {
            container_id: self.container_id,
            block_type: self.kind,
            written_by: self.space.run.user_id(),
        };
        Ok(app
            .store()
            .blocks_for_container_page(blocks, after, self.look, BLOCK_EXPORT_PAGE_BYTES)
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
mod tests {
    use super::{BLOCK_EXPORT_PAGE_SIZE, Block, BlockPage, FIRST_LOOK, Weighed, next_look, within};

    /// How many bodies the pages weigh to read `blocks` blocks of which a page keeps
    /// `fit` at most for their weight.
    fn weighed(blocks: i64, fit: i64) -> i64 {
        let (mut left, mut look, mut weighed) = (blocks, FIRST_LOOK, 0);
        while left > 0 {
            let looked = look.min(left);
            let kept = looked.min(fit);
            weighed += looked;
            left -= kept;
            let verdict = if kept < looked {
                Weighed::Cut {
                    kept: usize::try_from(kept).expect("a count"),
                }
            } else {
                Weighed::Fit
            };
            look = next_look(look, verdict);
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

    /// A block of the identifier `id`, with the body text `text`.
    fn block(id: &str, text: &str) -> Block {
        Block {
            id: id.to_owned(),
            title: text.to_owned(),
            ..Block::default()
        }
    }

    #[test]
    fn a_page_read_again_keeps_to_the_blocks_whose_typing_was_stored() {
        let first = BlockPage {
            blocks: vec![block("a", "before")],
            more: false,
            cut: true,
        };
        let again = BlockPage {
            blocks: vec![block("a", "stored"), block("b", "never stored")],
            more: false,
            cut: false,
        };
        let page = within(&first, again);
        assert_eq!(page.blocks, vec![block("a", "stored")], "as stored now");
        assert!(page.more, "the block past it is read on the next page");

        let again = BlockPage {
            blocks: vec![block("a", "stored")],
            more: false,
            cut: false,
        };
        assert!(!within(&first, again).more, "nothing past it");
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

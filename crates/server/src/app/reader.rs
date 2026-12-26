//! The reader of a workspace: pages its members clip, kept as Markdown snapshots that
//! read offline; the RSS and Atom feeds it subscribes to; and the passages marked in
//! them, which become the marker's FSRS cards.
//!
//! What the reader fetches it fetches through the guard of the requests to addresses
//! people named ([`crate::egress`]): the address given and each redirect is checked
//! before anything is sent to it ([`target`]), the fetch ends within 10 seconds and 5 MiB
//! ([`fetch`]), and a user asks for at most 30 fetches a minute ([`limits`]). The page is
//! read as a browser reads it ([`dom`]) and written as Markdown, never as HTML
//! ([`markdown`], [`article`], [`feed`]). The reader is of the organizations people
//! share: a user's own space has none, for what it fetches leaves the server.
//!
//! Nothing of the reader is told anybody else: no broadcast, webhook, search index or
//! AI of the server sees it. Besides the workspace's routes, the MCP tools
//! `list_reader_items` and `clip_reader_url` reach it, for a token let into the
//! workspace; an agent's address is fetched through the same guard as a person's.

mod article;
pub(in crate::app) mod charset;
pub(in crate::app) mod dom;
mod feed;
mod fetch;
pub(in crate::app) mod limits;
mod markdown;
mod records;
mod target;
#[cfg(test)]
mod tests;

use fvoci_model::reader::{
    ClipReaderUrl, Clipped, CreateReaderFeed, FORCE_REFRESH_COOLDOWN_MS, FeedFetched, FeedRead,
    NewReaderItem, REFRESH_COOLDOWN_MS, ReaderRefresh, ReaderRefreshAll, ReaderRefreshOutcome,
    Subscribed,
};
use reqwest::Url;

pub(in crate::app) use self::dom::{Cut, Kind, MOST_NODES, Page, parse_until, read_within};
pub(crate) use self::fetch::ReaderClient;
use self::fetch::{Fetch, FetchError, Fetched};
pub(crate) use self::markdown::LocalTarget;
pub(super) use self::target::{TargetRefusal, first_target};
use super::App;
use crate::error::{AppError, ErrorKind, Reason};

/// What a clip asks for.
const PAGE_ACCEPT: &str = "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1";
/// What a feed's fetch asks for.
const FEED_ACCEPT: &str = "application/rss+xml,application/atom+xml,application/rdf+xml;q=0.9,application/xml;q=0.8,text/xml;q=0.8,*/*;q=0.1";
/// How many due feeds one refresh of them all takes.
const FEEDS_A_REFRESH: i64 = 5;

/// What a fetch of a page for its snapshot came to.
#[derive(Debug)]
pub(super) enum PageFetched {
    /// The page was read: its article.
    Read(NewReaderItem),
    /// It was not fetched, or not read, for the reason of this code.
    Missed(&'static str),
}

/// How a refresh of a feed is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refreshing {
    /// When it is due: 15 minutes after the last began; sooner, it is cooling down.
    WhenDue,
    /// By hand (`force`): a minute after the last began; sooner, it is refused.
    Forced,
}

impl App {
    fn reader_client(&self) -> &ReaderClient {
        &self.inner.reader
    }

    /// The addresses the reader may fetch from.
    pub(super) fn reader_addresses(&self) -> crate::egress::Addresses {
        self.reader_client().addresses()
    }

    /// The article of the page at `raw`, fetched and read as a clip's is, for an item
    /// kept without one: its address as fetched, never fetched again here.
    ///
    /// # Errors
    ///
    /// Returns 500 if the task that reads the page fails.
    pub(super) async fn fetch_article(&self, raw: &str) -> Result<PageFetched, AppError> {
        let url = match first_target(raw, self.reader_client().addresses()) {
            Ok(url) => url,
            Err(refusal) => return Ok(PageFetched::Missed(refusal.code())),
        };
        let fetched = match self
            .reader_client()
            .fetch(url.clone(), PAGE_ACCEPT, ("", ""))
            .await
        {
            Ok(Fetch::Fetched(fetched)) => fetched,
            Ok(Fetch::NotModified) => return Ok(PageFetched::Missed("status")),
            Err(error) => return Ok(PageFetched::Missed(error.code())),
        };
        if !is_page(&fetched.content_type) {
            return Ok(PageFetched::Missed("not_html"));
        }
        let mut item = read_page(fetched).await?;
        item.url = url.to_string();
        Ok(PageFetched::Read(item))
    }

    /// Counts a fetch of `user_id` against what they may ask for.
    fn allow_fetch(&self, user_id: &str) -> Result<(), AppError> {
        self.reader_client()
            .allowances
            .take(user_id, tokio::time::Instant::now())
            .map_err(AppError::rate_limited)
    }

    /// Counts up to `wanted` fetches of `user_id`, returning how many fit in their allowance.
    pub(super) fn allow_fetches(&self, user_id: &str, wanted: usize) -> Result<usize, AppError> {
        self.reader_client()
            .allowances
            .take_up_to(user_id, wanted, tokio::time::Instant::now())
            .map_err(AppError::rate_limited)
    }

    /// Clips the page at the request's `url` into the workspace: fetched, its article
    /// kept as Markdown. A page of an address the workspace keeps is answered as it is,
    /// not fetched again.
    ///
    /// # Errors
    ///
    /// Returns 400 for an address the reader does not fetch (`reader_url_refused`),
    /// 422 for a page it could not read (`reader_fetch_failed`), 429 past the fetches a
    /// user may ask for, and the store's refusals.
    pub async fn clip_reader_url(
        &self,
        (workspace_id, user_id): (&str, &str),
        request: &ClipReaderUrl,
    ) -> Result<Clipped, AppError> {
        let (raw, tags) = request.check()?;
        let url = first_target(&raw, self.reader_client().addresses()).map_err(url_refused)?;
        let store = self.store();
        if let Some(kept) = store.reader_item_at(workspace_id, url.as_str()).await? {
            let item = store.reader_item(workspace_id, &kept.id, user_id).await?;
            return Ok(Clipped {
                item,
                created: false,
            });
        }
        self.allow_fetch(user_id)?;
        let fetched = match self
            .reader_client()
            .fetch(url.clone(), PAGE_ACCEPT, ("", ""))
            .await
        {
            Ok(Fetch::Fetched(fetched)) => fetched,
            Ok(Fetch::NotModified) => return Err(fetch_failed("status")),
            Err(error) => return Err(fetch_error(error)),
        };
        let mut item = read_page(fetched).await?;
        item.url = url.to_string();
        item.tags = tags;
        let now = self.schedule_now_millis();
        Ok(store
            .save_reader_clip((workspace_id, user_id), &item, now)
            .await?)
    }

    /// Subscribes the workspace to the feed at the request's `url`: fetched and read,
    /// its entries kept as items while the workspace has room. A feed the workspace
    /// subscribes to already is answered as it is.
    ///
    /// # Errors
    ///
    /// As [`App::clip_reader_url`]: 422 for what is no RSS or Atom feed.
    pub async fn subscribe_reader_feed(
        &self,
        (workspace_id, user_id): (&str, &str),
        request: &CreateReaderFeed,
    ) -> Result<Subscribed, AppError> {
        let (raw, folder) = request.check()?;
        let url = first_target(&raw, self.reader_client().addresses()).map_err(url_refused)?;
        let store = self.store();
        if let Some(feed) = store.reader_feed_at(workspace_id, url.as_str()).await? {
            return Ok(Subscribed {
                feed,
                created: false,
                added: 0,
            });
        }
        self.allow_fetch(user_id)?;
        let read = match self
            .reader_client()
            .fetch(url.clone(), FEED_ACCEPT, ("", ""))
            .await
        {
            Ok(Fetch::Fetched(fetched)) => read_feed(fetched).await?,
            Ok(Fetch::NotModified) => FeedRead::Failed("status"),
            Err(error) => return Err(fetch_error(error)),
        };
        let FeedRead::Fetched(fetched, entries) = read else {
            return Err(fetch_failed("not_feed"));
        };
        let now = self.schedule_now_millis();
        let subscribed = store
            .subscribe_reader_feed(
                (workspace_id, user_id),
                (url.as_str(), &folder),
                (&fetched, &entries),
                now,
            )
            .await?;
        Ok(subscribed)
    }

    /// Refreshes a feed of the workspace, unless it was refreshed within 15 minutes;
    /// [`Refreshing::Forced`], unless within a minute.
    ///
    /// # Errors
    ///
    /// Returns 404 if the workspace has no such feed, and 429 for a forced refresh
    /// within a minute of the last or past the fetches a user may ask for.
    pub async fn refresh_reader_feed(
        &self,
        (workspace_id, user_id): (&str, &str),
        feed_id: &str,
        refreshing: Refreshing,
    ) -> Result<ReaderRefresh, AppError> {
        self.allow_fetch(user_id)?;
        let cooldown = match refreshing {
            Refreshing::WhenDue => REFRESH_COOLDOWN_MS,
            Refreshing::Forced => FORCE_REFRESH_COOLDOWN_MS,
        };
        if let Some(refresh) = self.refresh_one(workspace_id, feed_id, cooldown).await? {
            return Ok(refresh);
        }
        // Not taken: a feed that is not there is 404, forced or not.
        let feed = self.store().reader_feed(workspace_id, feed_id).await?.feed;
        if refreshing == Refreshing::Forced {
            let wait = u64::try_from(FORCE_REFRESH_COOLDOWN_MS).unwrap_or(60_000);
            return Err(AppError::rate_limited(std::time::Duration::from_millis(
                wait,
            )));
        }
        Ok(ReaderRefresh {
            feed,
            outcome: ReaderRefreshOutcome::CoolingDown,
            added: 0,
        })
    }

    /// Refreshes the workspace's feeds that are due, at most five at once, side by side.
    ///
    /// # Errors
    ///
    /// Returns 429 past the fetches a user may ask for, and the store's errors.
    pub async fn refresh_reader_feeds(
        &self,
        (workspace_id, user_id): (&str, &str),
    ) -> Result<ReaderRefreshAll, AppError> {
        let now = self.schedule_now_millis();
        let (due, total) = self
            .store()
            .due_reader_feeds(workspace_id, (REFRESH_COOLDOWN_MS, now), FEEDS_A_REFRESH)
            .await?;
        if due.is_empty() {
            return Ok(ReaderRefreshAll {
                refreshed: Vec::new(),
                remaining: 0,
            });
        }
        let allowed = self.allow_fetches(user_id, due.len())?;
        let asked = due[..allowed]
            .iter()
            .map(|feed_id| self.refresh_one(workspace_id, feed_id, REFRESH_COOLDOWN_MS));
        let mut refreshed = Vec::new();
        let mut gone = 0_u64;
        for refresh in futures_util::future::join_all(asked).await {
            match refresh {
                Ok(Some(refresh)) => refreshed.push(refresh),
                Ok(None) => {}
                // A feed unsubscribed concurrently during the batch must not abort the rest.
                Err(error) if error.kind() == ErrorKind::NotFound => gone += 1,
                Err(error) => return Err(error),
            }
        }
        let taken = u64::try_from(refreshed.len()).unwrap_or(0) + gone;
        Ok(ReaderRefreshAll {
            refreshed,
            remaining: total.saturating_sub(taken),
        })
    }

    /// Takes the refresh of a feed if none began within `cooldown` milliseconds, fetches
    /// it, and writes what it brought. `None` if another took it.
    async fn refresh_one(
        &self,
        workspace_id: &str,
        feed_id: &str,
        cooldown: i64,
    ) -> Result<Option<ReaderRefresh>, AppError> {
        let store = self.store();
        let now = self.schedule_now_millis();
        let Some(state) = store
            .claim_reader_feed_refresh((workspace_id, feed_id), cooldown, now)
            .await?
        else {
            return Ok(None);
        };
        let read = match first_target(&state.feed.feed_url, self.reader_client().addresses()) {
            Err(refusal) => FeedRead::Failed(refusal.code()),
            Ok(url) => {
                let validators = (state.etag.as_str(), state.last_modified.as_str());
                match self
                    .reader_client()
                    .fetch(url, FEED_ACCEPT, validators)
                    .await
                {
                    Ok(Fetch::Fetched(fetched)) => read_feed(fetched).await?,
                    Ok(Fetch::NotModified) => FeedRead::NotModified,
                    Err(error) => FeedRead::Failed(error.code()),
                }
            }
        };
        let outcome = match &read {
            FeedRead::Fetched(..) => ReaderRefreshOutcome::Refreshed,
            FeedRead::NotModified => ReaderRefreshOutcome::NotModified,
            FeedRead::Failed(_) => ReaderRefreshOutcome::Failed,
        };
        let now = self.schedule_now_millis();
        let (feed, added) = store
            .finish_reader_feed_refresh((workspace_id, feed_id), &read, now)
            .await?;
        Ok(Some(ReaderRefresh {
            feed,
            outcome,
            added,
        }))
    }
}

/// The item of a page fetched, read off the runtime's workers.
async fn read_page(fetched: Fetched) -> Result<NewReaderItem, AppError> {
    if !is_page(&fetched.content_type) {
        return Err(fetch_failed("not_html"));
    }
    let Fetched {
        url,
        content_type,
        body,
        ..
    } = fetched;
    let article = tokio::task::spawn_blocking(move || {
        let text = charset::decode(&body, &content_type);
        article::article(dom::parse(&text), &url).with_url(&url)
    })
    .await
    .map_err(|error| AppError::internal(format_args!("the reader's page task failed: {error}")))?;
    Ok(article)
}

/// Whether an answer of `content_type` is a page the reader reads: HTML, or untyped.
fn is_page(content_type: &str) -> bool {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    matches!(media.as_str(), "" | "text/html" | "application/xhtml+xml")
}

/// `text` as one paragraph of Markdown that reads as the text, its markup escaped, at
/// most `limit` characters: what a person wrote, kept as an item's snapshot is.
pub(super) fn plain_markdown(text: &str, limit: usize) -> String {
    markdown::plain(text, limit)
}

/// What a feed fetched brought, read off the runtime's workers.
async fn read_feed(fetched: Fetched) -> Result<FeedRead, AppError> {
    let Fetched {
        url,
        content_type,
        body,
        etag,
        last_modified,
    } = fetched;
    tokio::task::spawn_blocking(move || {
        let text = charset::decode(&body, &content_type);
        match feed::parse(&text, &url) {
            Ok(feed) => {
                let host = url.host_str().unwrap_or_default().to_owned();
                let site_url = article::keepable(&url, &feed.site_url).unwrap_or_default();
                let fetched = FeedFetched {
                    title: if feed.title.is_empty() {
                        host
                    } else {
                        feed.title
                    },
                    site_url,
                    etag,
                    last_modified,
                };
                FeedRead::Fetched(fetched, feed.entries)
            }
            Err(_) => FeedRead::Failed("not_feed"),
        }
    })
    .await
    .map_err(|error| AppError::internal(format_args!("the reader's feed task failed: {error}")))
}

impl article::Article {
    /// The item of the article, read from `url`.
    fn with_url(self, url: &Url) -> NewReaderItem {
        NewReaderItem {
            url: url.to_string(),
            canonical_url: self.canonical_url.unwrap_or_else(|| url.to_string()),
            title: self.title,
            site_name: self.site_name,
            author: self.author,
            excerpt: self.excerpt,
            content_markdown: self.markdown,
            reading_minutes: self.reading_minutes,
            published_at: self.published_at,
            tags: Vec::new(),
        }
    }
}

fn url_refused(refusal: TargetRefusal) -> AppError {
    let detail = match refusal {
        TargetRefusal::NotUrl => "the address is not a URL",
        TargetRefusal::TooLong => "the address is longer than 2048 characters",
        TargetRefusal::Refused(refusal) => return refused_with(refusal.to_string()),
    };
    refused_with(detail.to_owned())
}

fn refused_with(detail: String) -> AppError {
    AppError::bad_request(detail)
        .with_reason(Reason::ReaderUrlRefused)
        .with_field("url")
}

fn fetch_error(error: FetchError) -> AppError {
    match error {
        FetchError::Target(refusal) => url_refused(refusal),
        error => fetch_failed(error.code()),
    }
}

fn fetch_failed(code: &str) -> AppError {
    AppError::unprocessable_entity(format_args!("the page or feed could not be read: {code}"))
        .with_reason(Reason::ReaderFetchFailed)
}

/// The Markdown of an HTML page of an imported bundle (a page of a Common Cartridge), as
/// the reader writes a page it clips: what runs or embeds left out, every letter of the
/// text escaped, a link or image written only to an `http`/`https` address or to what
/// `local` says of a bundle-relative one, at most `most_chars` characters, read until
/// `ends` at the latest.
pub(crate) fn html_to_markdown(
    html: &str,
    ends: std::time::Instant,
    most_chars: usize,
    local: LocalTarget<'_>,
) -> String {
    let page = dom::parse_until(html, ends);
    let body = page.elements("body").first().copied().unwrap_or(0);
    // A base no relative address joins: what `local` does not know is left as text.
    let Ok(base) = Url::parse("about:blank") else {
        return String::new();
    };
    markdown::render_with(&page, &[body], &base, most_chars, Some(local))
}

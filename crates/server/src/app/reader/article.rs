//! What the reader keeps of a web page: its article, as Markdown, and what the page says
//! of itself (title, site, author, summary, date, canonical address).
//!
//! The article is found as the browsers' reading views find it: blocks whose names say
//! they are no part of it (comments, menus, sharing, advertisements) are taken out, each
//! paragraph of some length scores its parent and, by half, its grandparent, the scores
//! fall with the share of their text in links, and the best scored element is the
//! article, with those of its siblings that score near it or are paragraphs of text.

use std::collections::HashMap;

use fvoci_model::reader::{
    BYLINE_MAX_CHARS, CONTENT_MAX_CHARS, EXCERPT_MAX_CHARS, TITLE_MAX_CHARS, URL_MAX_CHARS,
    plain_line,
};
use reqwest::Url;

use super::dom::{Kind, Page};
use super::markdown::{is_hidden, render};

/// Names of a class or an identifier of what is no part of an article.
const UNLIKELY: [&str; 30] = [
    "ad-break",
    "agegate",
    "banner",
    "breadcrumb",
    "combx",
    "comment",
    "community",
    "cookie",
    "disqus",
    "extra",
    "footer",
    "gdpr",
    "legends",
    "menu",
    "modal",
    "navbar",
    "newsletter",
    "pager",
    "pagination",
    "popup",
    "promo",
    "related",
    "remark",
    "replies",
    "share",
    "shoutbox",
    "sidebar",
    "social",
    "sponsor",
    "subscribe",
];
/// Names of a class or an identifier that keep an element [`UNLIKELY`] names.
const MAYBE: [&str; 8] = [
    "article", "body", "column", "content", "main", "post", "entry", "story",
];
/// Names that raise the score of an element.
const POSITIVE: [&str; 9] = [
    "article", "blog", "body", "content", "entry", "main", "post", "story", "text",
];
/// Names that lower it.
const NEGATIVE: [&str; 14] = [
    "banner", "comment", "contact", "foot", "footnote", "masthead", "meta", "outbrain", "promo",
    "related", "share", "sidebar", "sponsor", "widget",
];
/// The elements of a page that are never part of its article.
const NEVER: [&str; 3] = ["nav", "aside", "footer"];
/// The elements that score their parents.
const SCORING: [&str; 4] = ["p", "pre", "td", "blockquote"];

/// What the reader keeps of a page.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Article {
    pub(super) title: String,
    pub(super) site_name: String,
    pub(super) author: String,
    pub(super) excerpt: String,
    pub(super) published_at: Option<i64>,
    /// The address the page names as its own, if it names one that may be kept.
    pub(super) canonical_url: Option<String>,
    pub(super) markdown: String,
    pub(super) reading_minutes: u32,
}

/// The article of `page`, read from `url`.
pub(super) fn article(mut page: Page, url: &Url) -> Article {
    let base = page
        .elements("base")
        .first()
        .and_then(|&base| page.attr(base, "href"))
        .and_then(|href| keepable(url, href))
        .and_then(|href| Url::parse(&href).ok())
        .unwrap_or_else(|| url.clone());
    let meta = metadata(&page);
    let said = |keys: &[&str]| keys.iter().find_map(|key| meta.get(*key)).cloned();
    let mut title = said(&["og:title", "twitter:title"]).unwrap_or_default();
    if title.trim().is_empty() {
        title = first_text(&page, "title")
            .or_else(|| first_text(&page, "h1"))
            .unwrap_or_default();
    }
    let host = url
        .host_str()
        .map_or_default(|host| {
            host.strip_prefix("www.")
                .filter(|rest| !rest.is_empty())
                .unwrap_or(host)
        })
        .to_owned();
    let site_name = said(&["og:site_name", "application-name"]).unwrap_or_else(|| host.clone());
    let author = said(&["author", "article:author", "byl"])
        .filter(|author| !author.starts_with("http"))
        .unwrap_or_default();
    let published_at = said(&[
        "article:published_time",
        "og:published_time",
        "date",
        "pubdate",
    ])
    .or_else(|| {
        page.elements("time")
            .first()
            .and_then(|&at| page.attr(at, "datetime"))
            .map(str::to_owned)
    })
    .and_then(|date| timestamp(&date));
    let canonical_url = page
        .elements("link")
        .into_iter()
        .find(|&link| {
            page.attr(link, "rel")
                .is_some_and(|rel| rel.eq_ignore_ascii_case("canonical"))
        })
        .and_then(|link| page.attr(link, "href"))
        .and_then(|href| keepable(&base, href));
    let roots = content(&mut page);
    let markdown = render(&page, &roots, &base, CONTENT_MAX_CHARS);
    let mut excerpt =
        said(&["og:description", "description", "twitter:description"]).unwrap_or_default();
    if excerpt.trim().is_empty() {
        excerpt = roots
            .iter()
            .flat_map(|&root| page.descendants(root))
            .filter(|&at| page.tag(at) == "p")
            .map(|at| page.text(at))
            .find(|text| text.trim().chars().count() >= 40)
            .unwrap_or_default();
    }
    let title = plain_line(&title, TITLE_MAX_CHARS);
    let title = if !title.is_empty() {
        title
    } else if !host.is_empty() {
        plain_line(&host, TITLE_MAX_CHARS)
    } else {
        plain_line(url.as_str(), TITLE_MAX_CHARS)
    };
    Article {
        title,
        site_name: plain_line(&site_name, BYLINE_MAX_CHARS),
        author: plain_line(&author, BYLINE_MAX_CHARS),
        excerpt: plain_line(&excerpt, EXCERPT_MAX_CHARS),
        published_at,
        canonical_url,
        reading_minutes: reading_minutes(&markdown),
        markdown,
    }
}

/// The address `raw`, read against `base`, as the reader keeps one: `http` or `https`,
/// with a host and no credentials, without its fragment, at most [`URL_MAX_CHARS`] long.
/// An empty `raw` names nothing (read against `base`, it would name `base` itself).
pub(super) fn keepable(base: &Url, raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut url = base.join(raw).ok()?;
    url.set_fragment(None);
    let fit = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= URL_MAX_CHARS;
    fit.then(|| url.to_string())
}

/// The time `text` names, in milliseconds: an RFC 3339 time or a day (at its midnight,
/// UTC), between 1970 and 9999.
pub(super) fn timestamp(text: &str) -> Option<i64> {
    let text = text.trim();
    let millis = text
        .parse::<jiff::Timestamp>()
        .map(jiff::Timestamp::as_millisecond)
        .ok()
        .or_else(|| {
            let day = text.get(..10)?.parse::<jiff::civil::Date>().ok()?;
            let midnight = day.to_datetime(jiff::civil::Time::midnight());
            let at = jiff::tz::Offset::UTC.to_timestamp(midnight).ok()?;
            Some(at.as_millisecond())
        })?;
    (0..=253_402_300_799_999)
        .contains(&millis)
        .then_some(millis)
}

/// The minutes the text of `markdown` takes to read: 220 words, or 500 letters of a
/// script written without spaces, a minute. At least 1.
pub(super) fn reading_minutes(markdown: &str) -> u32 {
    let mut words = 0_u64;
    let mut letters = 0_u64;
    for word in markdown.split_whitespace() {
        let dense = word.chars().filter(|c| is_dense(*c)).count();
        letters += u64::try_from(dense).unwrap_or(0);
        if dense == 0 {
            words += 1;
        }
    }
    let minutes = (words * 500 + letters * 220).div_ceil(220 * 500);
    u32::try_from(minutes.clamp(1, 10_000)).unwrap_or(1)
}

/// Whether `c` is a letter of Korean, Chinese or Japanese.
fn is_dense(c: char) -> bool {
    matches!(u32::from(c), 0x1100..=0x11FF | 0x3040..=0x30FF | 0x3130..=0x318F | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF)
}

/// The `<meta>` of the page: by `property` or `name`, in small letters, the first of
/// each.
fn metadata(page: &Page) -> HashMap<String, String> {
    let mut meta = HashMap::new();
    for at in page.elements("meta") {
        let key = page.attr(at, "property").or_else(|| page.attr(at, "name"));
        if let (Some(key), Some(content)) = (key, page.attr(at, "content")) {
            meta.entry(key.trim().to_ascii_lowercase())
                .or_insert_with(|| content.to_owned());
        }
    }
    meta
}

fn first_text(page: &Page, tag: &str) -> Option<String> {
    page.elements(tag)
        .into_iter()
        .map(|at| page.text(at))
        .find(|text| !text.trim().is_empty())
}

/// The class and the identifier of an element, in small letters.
fn names(page: &Page, index: usize) -> String {
    let class = page.attr(index, "class").unwrap_or_default();
    let id = page.attr(index, "id").unwrap_or_default();
    format!("{class} {id}").to_ascii_lowercase()
}

/// The nodes of the article of `page`, after what is no part of one is taken out.
fn content(page: &mut Page) -> Vec<usize> {
    let body = page.elements("body").first().copied().unwrap_or(0);
    prune(page, body);
    let stats = subtree_stats(page);
    let live = page.descendants(body);
    let mut scores: HashMap<usize, f64> = HashMap::new();
    for &at in &live {
        if !SCORING.contains(&page.tag(at)) {
            continue;
        }
        let stat = stats[at];
        let length = stat.trimmed_len();
        if length < 25 {
            continue;
        }
        let score = 1.0
            + f64::from(u32::try_from(stat.commas).unwrap_or(u32::MAX))
            + f64::from(u32::try_from(length / 100).unwrap_or(3).min(3));
        let parent = page.item(at).parent;
        let grandparent = page.item(parent).parent;
        *scores
            .entry(parent)
            .or_insert_with(|| base_score(page, parent)) += score;
        if grandparent != parent {
            *scores
                .entry(grandparent)
                .or_insert_with(|| base_score(page, grandparent)) += score / 2.0;
        }
    }
    let weighed: Vec<(usize, f64)> = scores
        .iter()
        .map(|(&at, &score)| (at, score * (1.0 - stats[at].link_density())))
        .collect();
    let Some(&(top, best)) = weighed
        .iter()
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
    else {
        return fallback(page, body, &live);
    };
    if best < 5.0 {
        return fallback(page, body, &live);
    }
    let weighed: HashMap<usize, f64> = weighed.into_iter().collect();
    let parent = page.item(top).parent;
    if parent == top {
        return vec![top];
    }
    let threshold = (best * 0.2).max(10.0);
    page.item(parent)
        .children
        .iter()
        .copied()
        .filter(|&sibling| {
            if sibling == top
                || weighed
                    .get(&sibling)
                    .is_some_and(|score| *score >= threshold)
            {
                return true;
            }
            if page.tag(sibling) != "p" {
                return false;
            }
            let stat = stats[sibling];
            let length = stat.trimmed_len();
            let density = stat.link_density();
            (length > 80 && density < 0.25)
                || (length > 0 && density == 0.0 && stat.ends_with_period())
        })
        .collect()
}

/// The article where no paragraph scores: the live `<article>`, `<main>` or body.
fn fallback(page: &Page, body: usize, live: &[usize]) -> Vec<usize> {
    let found = live
        .iter()
        .copied()
        .find(|&at| page.tag(at) == "article")
        .or_else(|| live.iter().copied().find(|&at| page.tag(at) == "main"));
    vec![found.unwrap_or(body)]
}

/// Takes out of the page what is under `root` and no part of an article.
fn prune(page: &mut Page, root: usize) {
    let mut removed = vec![false; page.len()];
    let mut stack = vec![root];
    while let Some(at) = stack.pop() {
        if matches!(page.item(at).kind, Kind::Text(_)) {
            continue;
        }
        let tag = page.tag(at);
        if at != root
            && (NEVER.contains(&tag)
                || is_hidden(page, at)
                || (!matches!(tag, "body" | "article" | "main" | "a") && is_unlikely(page, at)))
        {
            removed[at] = true;
            continue;
        }
        stack.extend(page.item(at).children.iter().copied());
    }
    page.prune_all(&removed);
}

fn is_unlikely(page: &Page, index: usize) -> bool {
    if page.attr(index, "class").is_none() && page.attr(index, "id").is_none() {
        return false;
    }
    let names = names(page, index);
    UNLIKELY.iter().any(|name| names.contains(name))
        && !MAYBE.iter().any(|name| names.contains(name))
}

/// The score an element starts with: by its name, and by its class and identifier.
fn base_score(page: &Page, index: usize) -> f64 {
    let by_tag = match page.tag(index) {
        "div" => 5.0,
        "pre" | "td" | "blockquote" => 3.0,
        "address" | "ol" | "ul" | "dl" | "dd" | "dt" | "li" | "form" => -3.0,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" => -5.0,
        _ => 0.0,
    };
    let names = names(page, index);
    let positive = if POSITIVE.iter().any(|name| names.contains(name)) {
        25.0
    } else {
        0.0
    };
    let negative = if NEGATIVE.iter().any(|name| names.contains(name)) {
        25.0
    } else {
        0.0
    };
    by_tag + positive - negative
}

/// Text statistics of one subtree, computed bottom-up in a single pass.
#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    total_chars: usize,
    non_ws_chars: usize,
    leading_ws: usize,
    trailing_ws: usize,
    commas: usize,
    linked_non_ws: usize,
    last_non_ws: Option<char>,
}

impl Stats {
    fn of_text(text: &str) -> Self {
        let mut stat = Self::default();
        for c in text.chars() {
            stat.total_chars += 1;
            if c.is_whitespace() {
                if stat.non_ws_chars == 0 {
                    stat.leading_ws += 1;
                }
                stat.trailing_ws += 1;
            } else {
                stat.non_ws_chars += 1;
                stat.trailing_ws = 0;
                stat.last_non_ws = Some(c);
                if matches!(c, ',' | '，' | '、') {
                    stat.commas += 1;
                }
            }
        }
        stat
    }

    fn push(&mut self, next: Self) {
        if self.non_ws_chars == 0 {
            self.leading_ws += next.leading_ws;
            self.trailing_ws = if next.non_ws_chars == 0 {
                self.total_chars + next.total_chars
            } else {
                next.trailing_ws
            };
        } else if next.non_ws_chars == 0 {
            self.trailing_ws += next.total_chars;
        } else {
            self.trailing_ws = next.trailing_ws;
        }
        self.total_chars += next.total_chars;
        self.non_ws_chars += next.non_ws_chars;
        self.commas += next.commas;
        self.linked_non_ws += next.linked_non_ws;
        if next.last_non_ws.is_some() {
            self.last_non_ws = next.last_non_ws;
        }
    }

    fn trimmed_len(self) -> usize {
        if self.non_ws_chars == 0 {
            0
        } else {
            self.total_chars - self.leading_ws - self.trailing_ws
        }
    }

    fn ends_with_period(self) -> bool {
        self.last_non_ws == Some('.')
    }

    fn link_density(self) -> f64 {
        if self.non_ws_chars == 0 {
            return 0.0;
        }
        let ratio = |count: usize| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
        (ratio(self.linked_non_ws) / ratio(self.non_ws_chars)).min(1.0)
    }
}

/// Computes [`Stats`] for every live node in `page` in a single bottom-up pass.
fn subtree_stats(page: &Page) -> Vec<Stats> {
    let mut stats = vec![Stats::default(); page.len()];
    let order = page.descendants(0);
    for &at in order.iter().rev() {
        stats[at] = match &page.item(at).kind {
            Kind::Text(text) => Stats::of_text(text),
            Kind::Document | Kind::Element { .. } => {
                let mut acc = Stats::default();
                for &child in &page.item(at).children {
                    acc.push(stats[child]);
                }
                if page.tag(at) == "a" {
                    acc.linked_non_ws = acc.non_ws_chars;
                }
                acc
            }
        };
    }
    stats
}

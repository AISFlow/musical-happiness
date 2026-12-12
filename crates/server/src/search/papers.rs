//! The papers of the library as a source of the workspace's search: 25B's search of
//! the papers (`Store::search_papers`, which reads what the caller reads: their own
//! items and files, and what is shared with the workspace), asked under the search's
//! one admission and by its one time, in a turn of the searches of the database as the
//! library's own search is (`App::papers_in_turn`). Each paper comes once, at the page
//! that matched best, its snippet the page's original text with what matched marked.

use std::collections::HashSet;
use std::time::Instant;

use fvoci_model::paper::{PAPER_SEARCH_MAX_LIMIT, PaperScope, PaperSearchHit, SnippetHighlight};
use fvoci_model::search::{HitKind, PaperPlace};
use fvoci_model::{SearchHit, SnippetPart};

use super::PapersAsked;
use super::find::Asked;
use crate::app::App;
use crate::error::AppError;

/// How many pages are asked for, for each hit asked: pages of one paper come once.
pub(super) const PAGES_A_HIT: usize = 3;

/// How many pages are asked for `limit` papers.
pub(super) fn pages_asked(limit: usize) -> usize {
    limit
        .saturating_mul(PAGES_A_HIT)
        .min(PAPER_SEARCH_MAX_LIMIT)
}

impl App {
    /// The papers that `asked` finds, where it looks at them; none where it does not.
    ///
    /// # Errors
    ///
    /// As [`App::search_papers_of`].
    pub(super) async fn papers_if_asked(
        &self,
        user_id: &str,
        workspace_id: &str,
        asked: &Asked,
        by: Instant,
    ) -> Result<Vec<SearchHit>, AppError> {
        if !asked.sources.papers {
            return Ok(Vec::new());
        }
        self.search_papers_of(user_id, workspace_id, asked, by)
            .await
    }

    /// The papers that `asked` finds for `user_id` in `workspace_id`, the best first,
    /// each once, by `by`.
    ///
    /// # Errors
    ///
    /// A 503 with the reason `search_unavailable` where no turn, no connection or no
    /// answer of the database comes by `by`, and the store's error otherwise.
    pub(super) async fn search_papers_of(
        &self,
        user_id: &str,
        workspace_id: &str,
        asked: &Asked,
        by: Instant,
    ) -> Result<Vec<SearchHit>, AppError> {
        let papers = PapersAsked {
            caller_id: user_id.to_owned(),
            workspace_id: workspace_id.to_owned(),
            query: asked.text.clone(),
            scope: PaperScope::All,
            limit: pages_asked(asked.limit),
        };
        let found = self.papers_in_turn(papers, by).await?;
        Ok(paper_hits(found.hits, asked.limit))
    }
}

/// The first `limit` papers of `pages`, each at its first page.
pub(super) fn paper_hits(pages: Vec<PaperSearchHit>, limit: usize) -> Vec<SearchHit> {
    let mut seen = HashSet::new();
    pages
        .into_iter()
        .filter_map(|page| {
            let id = paper_id(&page)?;
            seen.insert(id.clone()).then(|| paper_hit(id, page))
        })
        .take(limit)
        .collect()
}

/// What names a paper: its file, else its item in its library; `None` for neither.
fn paper_id(page: &PaperSearchHit) -> Option<String> {
    page.dav_node_id.clone().or_else(|| {
        let library = page.library_id.as_deref()?;
        let item = page.item_key.as_deref()?;
        Some(format!("{library}/{item}"))
    })
}

fn paper_hit(id: String, page: PaperSearchHit) -> SearchHit {
    let snippet = marked(&page.snippet, &page.highlights);
    SearchHit {
        id,
        kind: HitKind::Paper,
        container_id: None,
        container_kind: None,
        container_title: String::new(),
        title: page.title,
        number: None,
        card_key: None,
        page: page.page_number,
        file: None,
        paper: Some(PaperPlace {
            owner_id: page.owner_id,
            library_id: page.library_id,
            item_key: page.item_key,
            dav_node_id: page.dav_node_id,
        }),
        trip_day: None,
        snippet,
    }
}

/// `snippet` in stretches, those `highlights` cover (in characters, in order) marked.
fn marked(snippet: &str, highlights: &[SnippetHighlight]) -> Vec<SnippetPart> {
    let chars: Vec<char> = snippet.chars().collect();
    let mut parts = Vec::new();
    let mut at = 0;
    let mut push = |from: usize, to: usize, matched: bool| {
        if from < to {
            parts.push(SnippetPart {
                text: chars[from..to].iter().collect(),
                matched,
            });
        }
    };
    for highlight in highlights {
        let start = highlight.start.clamp(at, chars.len());
        let end = highlight.end.clamp(start, chars.len());
        push(at, start, false);
        push(start, end, true);
        at = end;
    }
    push(at, chars.len(), false);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> SnippetPart {
        SnippetPart {
            text: text.to_owned(),
            matched: false,
        }
    }

    fn hit(text: &str) -> SnippetPart {
        SnippetPart {
            text: text.to_owned(),
            matched: true,
        }
    }

    #[test]
    fn a_snippet_is_marked_where_its_highlights_are_in_characters() {
        let highlights = [
            SnippetHighlight { start: 3, end: 6 },
            SnippetHighlight { start: 9, end: 30 },
        ];
        assert_eq!(
            marked("인공지능 자연어 처리", &highlights),
            [plain("인공지"), hit("능 자"), plain("연어 "), hit("처리"),]
        );
        assert_eq!(marked("", &highlights), []);
        assert_eq!(marked("text", &[]), [plain("text")]);
        // Out of order or overlapping: never a character twice.
        let crossed = [
            SnippetHighlight { start: 2, end: 4 },
            SnippetHighlight { start: 1, end: 3 },
        ];
        assert_eq!(
            marked("abcdef", &crossed),
            [plain("ab"), hit("cd"), plain("ef")]
        );
    }
}

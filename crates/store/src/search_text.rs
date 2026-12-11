//! The search of the cards, pages, entries and units of a workspace in PostgreSQL, and
//! of cards by their number (`#12`).
//!
//! What was typed is asked of the analyzed index first (`workspace_search_fts`, see
//! [`crate::search_index`]), its lexemes as the analyzer reads them: Korean by its
//! morphemes, so that `환불 규정` finds `환불규정을`; the title above the body, the
//! files a block shows below both. Where that finds fewer than were asked for, what was
//! typed, with three letters or digits in a row, is looked for by its letters
//! (`workspace_search_trgm`): a part of a word in a title or a body (`port` finds
//! `report`), and a file's name by a part or a typo. Both are bounded before they rank
//! and stopped at the search's time; what they answer is identifiers, the best first,
//! each with the name of the file that matched where the block's own text did not,
//! which the caller checks against what the user reads.
//!
//! [`push_holds`] looks for a word by its letters, by position (`strpos`), for the
//! catalogs' entries.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use fvoci_model::{BlockType, SearchKind};
use unicode_normalization::UnicodeNormalization as _;

use crate::Store;
use crate::db::{Id, Ids, Scope, Sql};
use crate::error::StoreError;
use crate::search_docs::select_documents;

/// What a search of a workspace's text asks for.
#[derive(Debug, Clone, Copy)]
pub struct TextSearch<'a> {
    /// The workspace searched.
    pub workspace_id: &'a str,
    /// The boards, wikis, diaries and courses of the workspace searched; `None` for all
    /// of them.
    pub containers: Option<&'a [String]>,
    /// The one kind asked for, if one is.
    pub kind: Option<SearchKind>,
    /// Whether a block's own title and body are looked at; `false` finds it by the files
    /// it shows alone.
    pub own: bool,
    /// What was typed, analyzed; `None` where the analysis leaves no lexeme of it.
    pub query: Option<&'a fvoci_analyzer::Query>,
    /// What was typed, for the search by letters.
    pub typed: &'a str,
    /// Set once the statement is sent with time left: a search late after that was
    /// late in the database, and one late before it, for a connection.
    pub begun: &'a AtomicBool,
}

/// What a search for cards by their board-local number (`#12`) asks for.
#[derive(Debug, Clone, Copy)]
pub struct NumberSearch<'a> {
    /// The workspace searched.
    pub workspace_id: &'a str,
    /// The containers of the workspace searched; `None` for all of them.
    pub containers: Option<&'a [String]>,
    /// The card number to match exactly (1 or more).
    pub number: u32,
    /// Set once the statement is sent with time left.
    pub begun: &'a AtomicBool,
}

/// A card, a page, an entry or a unit a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHit {
    /// Its identifier.
    pub id: String,
    /// The name of the file it shows whose name or text matched, where its own title
    /// and body did not.
    pub file: Option<String>,
}

/// What came of a search by the letters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFound {
    /// What was found, the best first.
    Found(Vec<TextHit>),
    /// The database did not finish in the time the search had, and was stopped.
    OutOfTime,
}

/// A word as it is looked for: its ASCII letters in lower case, and nothing else
/// changed. It is looked for as text, by position (`strpos`), never as a pattern: no
/// character of it means anything but itself.
fn needle(word: &str) -> String {
    word.to_ascii_lowercase()
}

/// The forms a word is looked for in: composed (NFC), as the server stores text now,
/// and decomposed (NFD), as a title or a body pasted from macOS before that may hold it,
/// where the two differ. A word asked for in either form finds text stored in either.
fn needles(word: &str) -> (String, Option<String>) {
    let composed: String = needle(word).nfc().collect();
    let decomposed: String = composed.nfd().collect();
    let decomposed = (decomposed != composed).then_some(decomposed);
    (composed, decomposed)
}

/// Adds the condition, in parentheses, that the column `column` of `b`, with its ASCII
/// letters in lower case and no other letter changed, holds `word` in one of its
/// [`needles`]. `lower` changes ASCII letters alone under the collation `C`.
pub(crate) fn push_holds(sql: &mut Sql, column: &'static str, word: &str) {
    let (composed, decomposed) = needles(word);
    sql.push("(");
    push_holds_needle(sql, column, composed);
    if let Some(decomposed) = decomposed {
        sql.push(" OR ");
        push_holds_needle(sql, column, decomposed);
    }
    sql.push(")");
}

/// Adds the condition that `column` holds `needle` as it is.
fn push_holds_needle(sql: &mut Sql, column: &'static str, needle: String) {
    sql.push_bind(["strpos(lower(", column, " COLLATE \"C\"), "], needle)
        .push(") > 0");
}

impl Store {
    /// Up to `limit` of the blocks that `search` finds, the best first: those of the
    /// analyzed index, then those of the search by letters that it did not find.
    /// Stopped at `by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails otherwise than by the time.
    pub async fn search_text(
        &self,
        search: &TextSearch<'_>,
        limit: i64,
        by: Instant,
    ) -> Result<TextFound, StoreError> {
        let kinds = block_types(search.kind);
        let typed = search.typed.trim();
        // No text holds a NUL: what was typed with one finds nothing.
        if kinds.is_empty() || typed.contains('\0') {
            return Ok(TextFound::Found(Vec::new()));
        }
        let by_letters = has_trigram(typed);
        if search.query.is_none() && !by_letters {
            return Ok(TextFound::Found(Vec::new()));
        }
        let wanted = usize::try_from(limit).unwrap_or(0);
        self.with_conn(async |scope| {
            let mut hits: Vec<TextHit> = Vec::new();
            if let Some(query) = search.query {
                let sql = analyzed_statement(scope, search, &kinds, query, limit);
                match fetch_hits_by(scope, sql, search.begun, by).await? {
                    TextFound::Found(found) => hits = found,
                    TextFound::OutOfTime => return Ok(TextFound::OutOfTime),
                }
            }
            if hits.len() < wanted && by_letters {
                let sql = letters_statement(scope, search, &kinds, typed, limit);
                match fetch_hits_by(scope, sql, search.begun, by).await? {
                    TextFound::Found(found) => {
                        for hit in found {
                            if !hits.iter().any(|seen| seen.id == hit.id) {
                                hits.push(hit);
                            }
                        }
                    }
                    TextFound::OutOfTime => return Ok(TextFound::OutOfTime),
                }
            }
            hits.truncate(wanted);
            Ok(TextFound::Found(hits))
        })
        .await
    }

    /// Up to `limit` non-template cards of `search.workspace_id` whose `number` equals
    /// `search.number`, past `offset`, most recently changed first then by identifier.
    /// Stopped at `by`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails otherwise than by the time.
    pub async fn search_cards_by_number(
        &self,
        search: &NumberSearch<'_>,
        offset: i64,
        limit: i64,
        by: Instant,
    ) -> Result<TextFound, StoreError> {
        if search.number == 0 {
            return Ok(TextFound::Found(Vec::new()));
        }
        self.with_conn(async |scope| {
            let sql = number_statement(scope, search, offset, limit);
            fetch_hits_by(scope, sql, search.begun, by).await
        })
        .await
    }
}

/// Runs a search statement that selects identifiers and the names of the files that
/// matched under the deadline `by`, marking `begun` once sent with time remaining.
async fn fetch_hits_by(
    scope: &mut Scope<'_>,
    sql: Sql,
    begun: &AtomicBool,
    by: Instant,
) -> Result<TextFound, StoreError> {
    if Instant::now() < by {
        begun.store(true, Ordering::Release);
    }
    let Some(rows) = scope.fetch_all_by(sql, by).await? else {
        return Ok(TextFound::OutOfTime);
    };
    rows.iter()
        .map(|row| {
            Ok(TextHit {
                id: row.id(0)?,
                file: row.opt_text(1)?,
            })
        })
        .collect::<Result<Vec<TextHit>, StoreError>>()
        .map(TextFound::Found)
}

/// The statement of [`Store::search_cards_by_number`].
fn number_statement(scope: &Scope<'_>, search: &NumberSearch<'_>, offset: i64, limit: i64) -> Sql {
    let mut sql = select_documents(scope, "b.id, NULL::text");
    sql.push_bind(" AND bo.workspace_id = ", Id(search.workspace_id));
    if let Some(containers) = search.containers {
        sql.push(" AND b.container_id IN (")
            .bind_list(containers.iter().map(|id| Id(id)))
            .push(")");
    }
    sql.push_bind(" AND b.type = ", BlockType::Card.as_str())
        .push_bind(" AND b.number = ", i64::from(search.number))
        .push(" ORDER BY b.updated_at DESC, b.id")
        .push_bind(" LIMIT ", limit)
        .push_bind(" OFFSET ", offset);
    sql
}

/// The letters or digits in a row the search by letters needs: the trigram indexes have
/// a trigram of no fewer (`...` and `a.b` have none), and without one `pg_trgm` reads the
/// organization's whole index. The helpers refuse the same (`[[:alnum:]]{3}`).
const MIN_LETTERS: usize = 3;

/// Whether the search by letters can look for `text`: it has [`MIN_LETTERS`] letters or
/// digits in a row.
pub(crate) fn has_trigram(text: &str) -> bool {
    let mut run = 0;
    text.chars().any(|c| {
        run = if c.is_alphanumeric() { run + 1 } else { 0 };
        run >= MIN_LETTERS
    })
}

/// The block types `kind` asks for: every kind's where it is `None`.
pub(crate) fn block_types(kind: Option<SearchKind>) -> Vec<String> {
    let kinds = match kind {
        Some(kind) => vec![kind],
        None => SearchKind::BLOCK_KINDS.to_vec(),
    };
    kinds
        .into_iter()
        .filter_map(SearchKind::block_type)
        .map(|ty| ty.as_str().to_owned())
        .collect()
}

/// Adds the workspace, the containers (`NULL` for all of them), the types and whether a
/// block's own text is looked at, the first four arguments of both helpers.
pub(crate) fn push_where(sql: &mut Sql, search: &TextSearch<'_>, types: &[String]) {
    sql.bind(Id(search.workspace_id)).push(", ");
    match search.containers {
        Some(containers) => sql.bind(Ids(containers)),
        None => sql.push("NULL"),
    };
    sql.push(", ARRAY[")
        .bind_list(types.iter().cloned())
        .push("]::text[]")
        .push_bind(", ", search.own)
        .push("::boolean");
}

/// The statement that asks the analyzed index (`workspace_search_fts`).
fn analyzed_statement(
    scope: &Scope<'_>,
    search: &TextSearch<'_>,
    types: &[String],
    query: &fvoci_analyzer::Query,
    limit: i64,
) -> Sql {
    let mut sql = scope.sql("SELECT block_id, file_name FROM workspace_search_fts(");
    push_where(&mut sql, search, types);
    sql.push_bind(", ", query.tsquery())
        .push_bind("::tsquery, ", query.rank_tsquery())
        .push_bind("::tsquery, ", limit)
        .push("::integer)");
    sql
}

/// The statement that looks for what was typed by its letters (`workspace_search_trgm`).
fn letters_statement(
    scope: &Scope<'_>,
    search: &TextSearch<'_>,
    kinds: &[String],
    typed: &str,
    limit: i64,
) -> Sql {
    let mut sql = scope.sql("SELECT block_id, file_name FROM workspace_search_trgm(");
    push_where(&mut sql, search, kinds);
    sql.push_bind(", ", typed.nfc().collect::<String>())
        .push_bind(", ", limit)
        .push("::integer)");
    sql
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_by_letters_needs_three_letters_or_digits_in_a_row() {
        for text in ["보고서", "abc", "a 123", "x...abc", "ployme"] {
            assert!(has_trigram(text), "{text}");
        }
        for text in ["...", "???", "a.b.c", "ab cd", "가나", "", "--- ___", "%%%"] {
            assert!(!has_trigram(text), "{text}");
        }
    }

    #[test]
    fn a_word_is_looked_for_as_it_is_with_its_ascii_letters_in_lower_case() {
        assert_eq!(needle("환불"), "환불");
        assert_eq!(needle("100%"), "100%");
        assert_eq!(needle(r"A_b\C"), r"a_b\c");
        assert_eq!(needle("ÉTÉ API"), "ÉtÉ api");
    }

    #[test]
    fn a_word_is_looked_for_composed_and_decomposed() {
        let composed = "환불";
        let decomposed = "\u{1112}\u{116A}\u{11AB}\u{1107}\u{116E}\u{11AF}";
        let both = (composed.to_owned(), Some(decomposed.to_owned()));
        assert_eq!(needles(composed), both, "asked for in NFC");
        assert_eq!(needles(decomposed), both, "asked for in NFD");
        assert_eq!(needles("API"), ("api".to_owned(), None), "one form only");
    }
}

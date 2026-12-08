//! The search of a workspace's reader by the letters of its items: every word asked for
//! is in the title, the excerpt or the snapshot of what is found, as it is written there,
//! ASCII letters in either case. It reads as the search of the bodies in the database
//! does ([`crate::search_text`]): by position (`strpos`), never as a pattern, in the
//! composed and the decomposed form of each word.

use unicode_normalization::UnicodeNormalization as _;

use crate::db::Sql;

/// The columns of an item `ri` a word is looked for in.
const SEARCHED: [&str; 3] = ["ri.title", "ri.excerpt", "ri.content_markdown"];

/// Adds the condition, in parentheses, that every word is in one of [`SEARCHED`].
pub(super) fn push_every_word(sql: &mut Sql, words: &[String]) {
    sql.push("(");
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            sql.push(" AND ");
        }
        let (composed, decomposed) = needles(word);
        sql.push("(");
        for (column_index, column) in SEARCHED.into_iter().enumerate() {
            if column_index > 0 {
                sql.push(" OR ");
            }
            push_holds(sql, column, composed.clone());
            if let Some(decomposed) = decomposed.clone() {
                sql.push(" OR ");
                push_holds(sql, column, decomposed);
            }
        }
        sql.push(")");
    }
    sql.push(")");
}

/// The forms a word is looked for in: its ASCII letters in lower case, composed (NFC),
/// and decomposed (NFD) where the two differ.
fn needles(word: &str) -> (String, Option<String>) {
    let composed: String = word.to_ascii_lowercase().nfc().collect();
    let decomposed: String = composed.nfd().collect();
    let decomposed = (decomposed != composed).then_some(decomposed);
    (composed, decomposed)
}

/// Adds the condition that `column`, its ASCII letters in lower case (`lower` under
/// the collation `C`), holds `needle`.
fn push_holds(sql: &mut Sql, column: &'static str, needle: String) {
    sql.push_bind(["strpos(lower(", column, " COLLATE \"C\"), "], needle)
        .push(") > 0");
}

#[cfg(test)]
mod tests {
    use super::needles;

    #[test]
    fn a_word_is_looked_for_composed_and_decomposed() {
        assert_eq!(needles("Rust"), ("rust".to_owned(), None));
        let (composed, decomposed) = needles("한글");
        assert_eq!(composed, "한글");
        assert_eq!(
            decomposed.as_deref(),
            Some("\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af}")
        );
    }
}

//! What Meilisearch is asked: the body of a search, and the hits of its answer.
//!
//! What a user typed goes into `q`, as words, and nowhere else: whose documents the
//! search reaches is the `filter`, built apart ([`super::filter`]).

use serde_json::{Value, json};

use super::filter;
use super::index::CROP_WORDS;
use crate::search::backend::{Hit, snippet_parts};
use crate::search::query::{MATCH_END, MATCH_START, MatchBy, Scope};

/// What was typed, as the words it holds and nothing Meilisearch would read as more: a
/// double quote makes a phrase of what is between, and a hyphen before a word leaves
/// out the documents that hold it. Both are taken for a space and for nothing. Empty
/// where no word is left; and a search of nothing finds every document there is.
pub(super) fn literal(text: &str) -> String {
    let unquoted = text.replace('"', " ");
    let words: Vec<&str> = unquoted
        .split_whitespace()
        .map(|word| word.trim_start_matches('-'))
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ")
}

/// The request that finds up to `size` documents of the scope by `match_by`, past the
/// `from` that match best; `None` for words that hold no word.
///
/// For [`MatchBy::Text`], a document is found if its title and body together hold every
/// word, the title's first; a piece of its body comes back cut to a few words around
/// the first that matched, between the marks of [`MATCH_START`] and [`MATCH_END`]. For
/// [`MatchBy::CardNumber`], the cards whose `number` is it, the one written last first.
/// Of a document only its identifier and the digest it was indexed with come back.
pub(super) fn search(
    scope: &Scope<'_>,
    match_by: MatchBy<'_>,
    from: usize,
    size: usize,
) -> Option<Value> {
    match match_by {
        MatchBy::CardNumber(number) => Some(json!({
            "q": "",
            "filter": filter::of_card_number(scope, number),
            "sort": ["sent:desc", "container_id:asc"],
            "offset": from,
            "limit": size,
            "attributesToRetrieve": ["id", "digest"],
        })),
        MatchBy::Text(text) => {
            let words = literal(text);
            if words.is_empty() {
                return None;
            }
            Some(json!({
                "q": words,
                "filter": filter::of_scope(scope),
                "matchingStrategy": "all",
                "offset": from,
                "limit": size,
                "attributesToRetrieve": ["id", "digest"],
                "attributesToHighlight": ["body"],
                "highlightPreTag": MATCH_START.to_string(),
                "highlightPostTag": MATCH_END.to_string(),
                "attributesToCrop": ["body"],
                "cropLength": CROP_WORDS,
                "cropMarker": "",
            }))
        }
    }
}

/// The hit of one document of an answer: its identifier, its digest, and the piece of
/// its body that was marked, as stretches. `None` for a hit that has no identifier.
pub(super) fn hit(document: &Value) -> Option<Hit> {
    Some(Hit {
        id: document.get("id")?.as_str()?.to_owned(),
        digest: document
            .get("digest")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        snippet: document
            .pointer("/_formatted/body")
            .and_then(Value::as_str)
            .map_or_default(snippet_parts),
    })
}

#[cfg(test)]
mod tests {
    use fvoci_model::SearchKind;

    use super::*;
    use crate::search::query::Containers;

    fn wide() -> Scope<'static> {
        Scope::Workspace {
            org_id: "o1",
            workspace_id: "w1",
            containers: Containers::All,
            kind: None,
        }
    }

    #[test]
    fn what_was_typed_is_words_and_no_phrase_and_no_exclusion() {
        assert_eq!(literal("환불 규정"), "환불 규정");
        assert_eq!(literal("  환불   규정 "), "환불 규정");
        assert_eq!(literal(r#""환불 규정""#), "환불 규정");
        assert_eq!(literal("환불 -규정"), "환불 규정");
        assert_eq!(literal("e-mail --x"), "e-mail x");
        assert_eq!(literal(r#"" - -- """#), "");
        assert_eq!(literal(""), "");
    }

    #[test]
    fn a_search_of_no_word_is_none_and_is_not_asked() {
        for typed in ["", "-", r#""""#, " - \" - "] {
            assert!(
                search(&wide(), MatchBy::Text(typed), 0, 10).is_none(),
                "{typed:?}"
            );
        }
    }

    #[test]
    fn what_was_typed_is_in_the_words_of_the_search_and_nowhere_else() {
        let typed = r#"x" OR org_id != "} {"filter": "kind = card"#;
        let mut request = search(&wide(), MatchBy::Text(typed), 20, 5).expect("a search");
        assert_eq!(request["offset"], 20);
        assert_eq!(request["limit"], 5);
        assert_eq!(request["matchingStrategy"], "all");
        assert_eq!(
            request["filter"], r#"org_id = "o1" AND workspace_id = "w1""#,
            "the typed words are not in the filter"
        );
        assert_eq!(request["q"], literal(typed).as_str());
        request.as_object_mut().expect("an object").remove("q");
        let mut pending = vec![&request];
        while let Some(value) = pending.pop() {
            match value {
                Value::String(text) => {
                    assert!(
                        !text.contains("OR org_id") && !text.contains("kind = card"),
                        "{text}"
                    );
                }
                Value::Array(items) => pending.extend(items),
                Value::Object(members) => pending.extend(members.values()),
                _ => {}
            }
        }
    }

    #[test]
    fn a_search_is_held_to_its_organization_and_cuts_the_body() {
        let request = search(&wide(), MatchBy::Text("환불"), 0, 10).expect("a search");
        assert!(
            request["filter"]
                .as_str()
                .expect("a filter")
                .starts_with(r#"org_id = "o1" AND "#)
        );
        assert_eq!(
            request["attributesToCrop"],
            json!(["body"]),
            "never a whole body"
        );
        assert_eq!(request["highlightPreTag"], MATCH_START.to_string());
        assert_eq!(request["highlightPostTag"], MATCH_END.to_string());
        assert_eq!(request["cropMarker"], "");
        let numbered = search(&wide(), MatchBy::CardNumber(12), 0, 10).expect("a search");
        assert_eq!(
            numbered["filter"],
            r#"org_id = "o1" AND workspace_id = "w1" AND kind = "card" AND number = 12"#
        );
        assert_eq!(numbered["sort"], json!(["sent:desc", "container_id:asc"]));
        assert!(numbered.get("attributesToHighlight").is_none());
        let cards = Scope::Workspace {
            org_id: "o1",
            workspace_id: "w1",
            containers: Containers::All,
            kind: Some(SearchKind::Card),
        };
        assert_eq!(
            search(&cards, MatchBy::CardNumber(12), 0, 10).expect("a search")["filter"],
            r#"org_id = "o1" AND workspace_id = "w1" AND kind = "card" AND number = 12"#
        );
    }

    #[test]
    fn a_hit_is_the_identifier_the_digest_and_the_marked_piece_and_no_markup() {
        let found = json!({
            "id": "c1",
            "digest": "d1",
            "_formatted": {"id": "c1", "body": format!("결제 후 {MATCH_START}환불{MATCH_END}규정을 <b>따라</b>")},
        });
        let hit = hit(&found).expect("a hit");
        assert_eq!((hit.id.as_str(), hit.digest.as_str()), ("c1", "d1"));
        let shown: Vec<(&str, bool)> = hit
            .snippet
            .iter()
            .map(|part| (part.text.as_str(), part.matched))
            .collect();
        assert_eq!(
            shown,
            [
                ("결제 후 ", false),
                ("환불", true),
                ("규정을 <b>따라</b>", false)
            ],
            "markup in a body is text"
        );
        let bare = super::hit(&json!({"id": "c2"})).expect("a hit");
        assert_eq!((bare.digest.as_str(), bare.snippet.len()), ("", 0));
        assert!(super::hit(&json!({"digest": "d"})).is_none());
        assert!(super::hit(&json!({"id": 7})).is_none());
    }
}

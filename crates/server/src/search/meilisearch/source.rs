//! A card or a page as Meilisearch holds it.

use std::borrow::Cow;

use fvoci_model::SearchKind;
use fvoci_store::SearchDocument;
use serde_json::{Value, json};

use crate::search::document::digest;
use crate::search::version::DocumentVersion;

/// The most letters and digits in a row that are sent. Meilisearch crops a snippet to a
/// number of words, and a word as long as the body would be a snippet as long as it:
/// what is past this in a row is not sent, and so not found. (No sentence has one.)
const MOST_WORD_CHARS: usize = 1000;

/// `text`, without what is past [`MOST_WORD_CHARS`] letters and digits in a row.
fn shortened(text: &str) -> Cow<'_, str> {
    let mut run = 0;
    let too_long = text.chars().any(|c| {
        run = if c.is_alphanumeric() { run + 1 } else { 0 };
        run > MOST_WORD_CHARS
    });
    if !too_long {
        return Cow::Borrowed(text);
    }
    let mut run = 0;
    Cow::Owned(
        text.chars()
            .filter(|c| {
                run = if c.is_alphanumeric() { run + 1 } else { 0 };
                run <= MOST_WORD_CHARS
            })
            .collect(),
    )
}

/// The document of a card or a page, written with `version`: its identifier is the
/// primary key of the index, and the text of its body is the attribute `body`. The
/// digest is of the title and the text as they are, not as they are sent.
pub(super) fn source(document: &SearchDocument, version: DocumentVersion) -> Value {
    let mut doc = json!({
        "id": document.id,
        "sent": version.get(),
        "org_id": document.org_id,
        "workspace_id": document.workspace_id,
        "container_id": document.container_id,
        "kind": document.kind.as_str(),
        "digest": digest(&document.title, &document.text),
        "title": shortened(&document.title),
        "body": shortened(&document.text),
    });
    if document.kind == SearchKind::Card
        && let Some(number) = document.number
    {
        doc["number"] = json!(number);
    }
    doc
}

#[cfg(test)]
mod tests {
    use fvoci_model::ContainerKind;

    use super::super::index::settings;
    use super::*;

    fn card() -> SearchDocument {
        SearchDocument {
            id: "c".to_owned(),
            org_id: "o".to_owned(),
            workspace_id: "w".to_owned(),
            container_id: "b".to_owned(),
            container_kind: ContainerKind::Board,
            container_title: "Board".to_owned(),
            kind: SearchKind::Card,
            title: "제목".to_owned(),
            text: "본문".to_owned(),
            number: Some(12),
        }
    }

    #[test]
    fn a_document_has_what_the_index_filters_and_searches_by() {
        let version = crate::search::version::Versions::default().next();
        let doc = source(&card(), version);
        assert_eq!(doc["id"], "c", "the primary key");
        assert_eq!(doc["body"], "본문");
        assert_eq!(doc["digest"], digest("제목", "본문"));
        assert_eq!(doc["sent"], version.get());
        let settings = settings();
        for attribute in settings["filterableAttributes"].as_array().expect("a list") {
            let attribute = attribute.as_str().expect("a name");
            assert!(doc.get(attribute).is_some(), "{attribute} is a member");
        }
        for attribute in settings["searchableAttributes"].as_array().expect("a list") {
            let attribute = attribute.as_str().expect("a name");
            assert!(doc.get(attribute).is_some(), "{attribute} is a member");
        }
    }

    #[test]
    fn a_word_as_long_as_a_body_is_sent_short_and_the_digest_is_of_what_it_was() {
        let version = crate::search::version::Versions::default().next();
        let long = "x".repeat(2_000_000);
        let document = SearchDocument {
            title: format!("{} 제목", "t".repeat(5000)),
            text: format!("앞 {long} 뒤 {long}"),
            ..card()
        };
        let doc = source(&document, version);
        let body = doc["body"].as_str().expect("a body");
        assert_eq!(
            body,
            format!(
                "앞 {} 뒤 {}",
                "x".repeat(MOST_WORD_CHARS),
                "x".repeat(MOST_WORD_CHARS)
            )
        );
        assert_eq!(
            doc["title"].as_str().expect("a title"),
            format!("{} 제목", "t".repeat(MOST_WORD_CHARS))
        );
        assert_eq!(
            doc["digest"],
            digest(&document.title, &document.text),
            "of the title and the text as they are"
        );
    }

    #[test]
    fn text_with_no_word_that_long_is_sent_as_it_is() {
        let text = format!(
            "{} 끝!? {}",
            "한".repeat(MOST_WORD_CHARS),
            "a-b ".repeat(5000)
        );
        assert!(matches!(shortened(&text), Cow::Borrowed(_)));
        assert_eq!(shortened(&text), text);
        // A row of letters and digits ends at what is not one.
        let two = format!(
            "{}-{}",
            "y".repeat(MOST_WORD_CHARS + 1),
            "z".repeat(MOST_WORD_CHARS)
        );
        assert_eq!(
            shortened(&two),
            format!(
                "{}-{}",
                "y".repeat(MOST_WORD_CHARS),
                "z".repeat(MOST_WORD_CHARS)
            )
        );
    }

    #[test]
    fn only_a_card_carries_a_number() {
        let version = crate::search::version::Versions::default().next();
        let page = SearchDocument {
            kind: SearchKind::Page,
            container_kind: ContainerKind::Wiki,
            ..card()
        };
        assert!(source(&page, version).get("number").is_none());
    }
}

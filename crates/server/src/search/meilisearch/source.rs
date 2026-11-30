//! A card or a page as Meilisearch holds it.

use fvoci_model::SearchKind;
use fvoci_store::SearchDocument;
use serde_json::{Value, json};

use crate::search::document::digest;
use crate::search::version::DocumentVersion;

/// The document of a card or a page, written with `version`: its identifier is the
/// primary key of the index, and the text of its body is the attribute `body`.
pub(super) fn source(document: &SearchDocument, version: DocumentVersion) -> Value {
    let mut doc = json!({
        "id": document.id,
        "sent": version.get(),
        "org_id": document.org_id,
        "workspace_id": document.workspace_id,
        "container_id": document.container_id,
        "kind": document.kind.as_str(),
        "digest": digest(&document.title, &document.text),
        "title": document.title,
        "body": document.text,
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

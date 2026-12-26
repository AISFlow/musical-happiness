//! What the bodies a migration keeps say of the containers it leaves out as duplicates.

use std::collections::HashMap;

use fvoci_model::Body;
use serde_json::{Value, json};

use crate::app::import::staged::StagedContainer;
use crate::app::import::summary::{ImportSummary, ImportWarningCode};

/// The text of a reference to a block without a title.
const UNTITLED: &str = "Untitled";

/// Turns each reference and transclusion that names a block of a container left out
/// (`left_out`: identifier to title) into the title as text, and reports each body so
/// changed: the block is never made, and a body names no block the import did not make.
pub(super) fn unlink_left_out(
    containers: &mut [StagedContainer],
    left_out: &HashMap<String, String>,
    summary: &mut ImportSummary,
) {
    for block in containers.iter_mut().flat_map(|item| &mut item.blocks) {
        let Some(body) = &block.body else {
            continue;
        };
        if !body
            .linked_ids()
            .iter()
            .any(|id| left_out.contains_key(*id))
        {
            continue;
        }
        let mut document = body.document().clone();
        unlink_in(&mut document.0, left_out);
        match Body::parse(document) {
            Ok(unlinked) => {
                block.body = unlinked;
                summary.push_warning(
                    ImportWarningCode::UnresolvedReference,
                    &block.title,
                    "named a duplicate that was left out: the name is kept as text",
                );
            }
            Err(error) => summary.push_warning(
                ImportWarningCode::UnresolvedReference,
                &block.title,
                format!("names a duplicate that was left out and could not be unlinked: {error}"),
            ),
        }
    }
}

/// Replaces, below `node`, a reference to a block of `left_out` by its title and a
/// transclusion of one by a paragraph of its title.
fn unlink_in(node: &mut Value, left_out: &HashMap<String, String>) {
    let Some(children) = node.get_mut("content").and_then(Value::as_array_mut) else {
        return;
    };
    for child in children {
        let text = child
            .get("attrs")
            .and_then(|attrs| attrs.get("id"))
            .and_then(Value::as_str)
            .and_then(|id| left_out.get(id))
            .map(|title| {
                let title = if title.trim().is_empty() {
                    UNTITLED
                } else {
                    title
                };
                json!({"type": "text", "text": title})
            });
        let kind = child.get("type").and_then(Value::as_str);
        match (text, kind) {
            (Some(text), Some("reference")) => *child = text,
            (Some(text), Some("transclusion")) => {
                *child = json!({"type": "paragraph", "content": [text]});
            }
            _ => unlink_in(child, left_out),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use fvoci_model::{Block, BlockType, Body, Container, new_id};
    use serde_json::json;

    use super::unlink_left_out;
    use crate::app::import::staged::StagedContainer;
    use crate::app::import::summary::{ImportFormat, ImportSummary, ImportWarningCode};

    #[test]
    fn a_kept_page_names_a_left_out_card_by_its_title_and_keeps_the_rest() {
        let (gone, kept) = (new_id(), new_id());
        let body = Body::parse(json!({"type": "doc", "content": [
            {"type": "paragraph", "content": [
                {"type": "text", "text": "See "},
                {"type": "reference", "attrs": {"id": gone}},
                {"type": "reference", "attrs": {"id": kept}},
            ]},
            {"type": "transclusion", "attrs": {"id": gone}},
        ]}))
        .expect("a body");
        let page = Block {
            id: new_id(),
            block_type: BlockType::Page,
            title: "Plan".to_owned(),
            body,
            ..Block::default()
        };
        let mut containers = vec![StagedContainer {
            container: Container::default(),
            blocks: vec![page],
            files: Vec::new(),
        }];
        let mut summary = ImportSummary::new(ImportFormat::Notion);
        let left_out = HashMap::from([(gone, "Launch".to_owned())]);
        unlink_left_out(&mut containers, &left_out, &mut summary);

        let body = containers[0].blocks[0].body.as_ref().expect("still a body");
        assert_eq!(body.linked_ids(), [kept.as_str()], "{}", body.document());
        assert_eq!(
            body.text().matches("Launch").count(),
            2,
            "{}",
            body.document()
        );
        assert_eq!(summary.warnings.len(), 1, "{:?}", summary.warnings);
        assert_eq!(
            summary.warnings[0].code,
            ImportWarningCode::UnresolvedReference
        );
    }
}

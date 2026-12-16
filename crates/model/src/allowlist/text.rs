//! Plain text extraction for search indexing from an allowlisted document body.

use serde_json::Value;

use super::is_suggested_insertion;
use crate::BodyDocumentRef;

/// The words of a document without its structure, for searching: a line per paragraph,
/// heading, code block, formula block and toggle summary; empty lines left out. Mentions,
/// references, transclusions, bookmark cards, synced blocks, action buttons and file
/// blocks give nothing, nor does a suggested insertion nobody accepted yet.
pub(crate) fn plain_text(document: &impl BodyDocumentRef) -> String {
    let mut lines = Vec::new();
    collect_lines(document.as_body_document(), &mut lines);
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
}

/// The text a node gives to the line it is in, pushing the lines of the blocks below.
fn collect_lines(node: &Value, lines: &mut Vec<String>) -> String {
    let latex = || node["attrs"]["latex"].as_str().unwrap_or("").to_owned();
    match node["type"].as_str().unwrap_or("") {
        "text" if is_suggested_insertion(node) => String::new(),
        "text" => node["text"].as_str().unwrap_or("").to_owned(),
        "hardBreak" => "\n".to_owned(),
        "inlineMath" => latex(),
        "blockMath" => {
            lines.push(latex());
            String::new()
        }
        kind => {
            let inner: String = node["content"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|child| collect_lines(child, lines))
                .collect();
            if matches!(
                kind,
                "paragraph" | "heading" | "codeBlock" | "detailsSummary"
            ) {
                lines.push(inner);
            }
            String::new()
        }
    }
}

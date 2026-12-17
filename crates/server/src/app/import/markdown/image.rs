//! An image of Markdown, and fvoci's transclusion (`![[id]]`, `![[id#heading]]`), which
//! its own Markdown writes as an image of a wiki link; in a bundle's (`![[photo.png]]`)
//! such an image is the bundle's file.

use fvoci_model::{BodyNode, is_id};
use serde_json::{Value, json};

use super::{BodyContext, Converter, Dialect, Frame, InlineItem};
use crate::app::import::markdown_nodes::{ResolvedTarget, image_node, linked_text_node};
use crate::app::import::summary::{ImportWarningCode, truncate_chars};
use crate::error::AppError;

/// The longest heading a transclusion shows the part below, in UTF-16 code units, as the
/// allowlist has it.
const HEADING_MAX: usize = 300;

impl Converter<'_> {
    pub(super) fn finish_image(&mut self) -> Result<(), AppError> {
        let Some(Frame::Image { dest, alt, wiki }) = self.frames.pop() else {
            return Ok(());
        };
        // fvoci's own Markdown names a block by its identifier; a bundle's names one of
        // its files, an image among them, which is read as any image is.
        if wiki && self.dialect == Dialect::Fvoci {
            return self.push_transclusion(&dest);
        }
        match self.resolver.resolve_image(&dest) {
            ResolvedTarget::LocalImage { file_id } => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(image_node(&file_id, &alt)))?;
            }
            ResolvedTarget::LocalFile { file_id } if self.context == BodyContext::Document => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(BodyNode(
                    json!({"type": "file", "attrs": {"fileId": file_id}}),
                )))?;
            }
            ResolvedTarget::ExternalUrl => {
                let (node, kept_link) = linked_text_node(&alt, &dest);
                if kept_link {
                    self.note(
                        ImportWarningCode::ExternalImageLinked,
                        format!(
                            "external image URL kept as link without fetching: {}",
                            truncate_chars(&dest, 120)
                        ),
                    );
                    let len = node
                        .0
                        .get("text")
                        .and_then(Value::as_str)
                        .map_or(0, str::len);
                    self.bump_text_bytes(len)?;
                    self.bump_nodes(1)?;
                    self.push_inline(InlineItem::Node(node))?;
                } else {
                    self.note(
                        ImportWarningCode::MarkdownDegraded,
                        "external image with disallowed URL scheme dropped",
                    );
                    let safe_label = if alt.trim().is_empty() {
                        "[image]"
                    } else {
                        alt.trim()
                    };
                    self.bump_text_bytes(safe_label.len())?;
                    self.bump_nodes(1)?;
                    self.push_inline(InlineItem::Node(BodyNode(
                        json!({"type": "text", "text": safe_label}),
                    )))?;
                }
            }
            ResolvedTarget::MissingLocal
            | ResolvedTarget::InternalReference { .. }
            | ResolvedTarget::Mention { .. }
            | ResolvedTarget::LocalFile { .. } => {
                self.note(
                    ImportWarningCode::MissingLocalAsset,
                    format!(
                        "referenced image not found in bundle: {}",
                        truncate_chars(&dest, 120)
                    ),
                );
                let label = if alt.is_empty() { dest } else { alt };
                if !label.is_empty() {
                    self.push_text(&label)?;
                }
            }
        }
        Ok(())
    }

    /// A transclusion written `![[id]]` or `![[id#heading]]`: where a block as wide as
    /// the page stands (the document, a toggle) it is one, and elsewhere (a list, a
    /// quote, a cell, a heading) the reference to what it names. What names no block, or
    /// a heading longer than a transclusion holds, is the text it was written as.
    fn push_transclusion(&mut self, dest: &str) -> Result<(), AppError> {
        let (id, heading) = dest
            .split_once('#')
            .map_or((dest, None), |(id, heading)| (id, Some(heading.trim())));
        let id = id.trim();
        let heading = heading.filter(|heading| !heading.is_empty());
        let fits = heading.is_none_or(|heading| heading.encode_utf16().count() <= HEADING_MAX);
        if !is_id(id) || !fits {
            return self.push_text(&format!("![[{dest}]]"));
        }
        self.bump_nodes(1)?;
        if !self.holds_wide_block() {
            return self.push_inline(InlineItem::Node(BodyNode(
                json!({"type": "reference", "attrs": {"id": id}}),
            )));
        }
        let node = BodyNode(match heading {
            Some(heading) => {
                json!({"type": "transclusion", "attrs": {"id": id, "heading": heading}})
            }
            None => json!({"type": "transclusion", "attrs": {"id": id}}),
        });
        self.push_inline(InlineItem::BlockBreak(node))
    }

    /// Whether the line being read stands where a block as wide as the page may: in the
    /// document itself or in what a toggle hides, not in a list, a quote, a callout, a
    /// cell or a heading.
    fn holds_wide_block(&self) -> bool {
        for frame in self.frames.iter().rev() {
            match frame {
                Frame::Paragraph(_) | Frame::Link { .. } => {}
                Frame::Root(_) | Frame::Details { kept: true, .. } => return true,
                _ => return false,
            }
        }
        false
    }
}

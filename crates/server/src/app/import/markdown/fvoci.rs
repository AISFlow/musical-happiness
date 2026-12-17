//! The Markdown fvoci writes a body in and reads back: formulas (`$…$`, `$$…$$`),
//! references (`[[id]]`) and mentions (`@[name](fvoci-user://id)`), besides what the
//! importers read.

use fvoci_model::{BodyNode, is_id};
use pulldown_cmark::Options;
use serde_json::{Value, json};

use super::super::summary::{ImportWarningCode, truncate_chars};
use super::{
    AssetResolver, BodyContext, Converter, Frame, InlineItem, MarkdownBlocks, ResolvedTarget,
    collect_plain_text, convert, image_node,
};
use crate::error::AppError;

/// Converts Markdown with Obsidian/Markdown `[[WikiLink]]` and `[[Page|Alias]]` syntax
/// enabled for external imports (Notion/Markdown bundles).
///
/// # Errors
///
/// As [`super::markdown_to_blocks`].
pub(crate) fn markdown_to_blocks_with_wikilinks(
    markdown: &str,
    context: BodyContext,
    max_depth: usize,
    resolver: &mut dyn AssetResolver,
) -> Result<MarkdownBlocks, AppError> {
    convert(markdown, context, max_depth, resolver, Dialect::Bundle)
}

/// Converts Markdown as fvoci writes a body in it ([`crate::app::body_markdown`]):
/// as [`markdown_to_blocks`] does, and besides `$…$` is an inline formula, `$$…$$` a
/// formula of its own, and `[[id]]` a reference to a card or a page.
///
/// # Errors
///
/// As [`markdown_to_blocks`].
pub(crate) fn fvoci_markdown_to_blocks(
    markdown: &str,
    max_depth: usize,
    resolver: &mut dyn AssetResolver,
) -> Result<MarkdownBlocks, AppError> {
    convert(
        markdown,
        BodyContext::Document,
        max_depth,
        resolver,
        Dialect::Fvoci,
    )
}

/// What Markdown is read as. Each reads `CommonMark` with GitHub's tables, strikethrough,
/// task lists and alerts (`> [!NOTE]`, a callout); the two besides plain differ in what
/// `[[Target]]` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    /// What the importers of Trello and Notion pages read: no wikilinks, no formulas.
    Plain,
    /// An exported bundle's (Obsidian, Notion): `[[Target]]` and `[[Target|Alias]]` name
    /// a page or file of the bundle ([`AssetResolver::resolve_wikilink`]).
    Bundle,
    /// fvoci's own ([`crate::app::body_markdown`]): `[[id]]` names a card or page, and
    /// `$…$` and `$$…$$` are formulas.
    Fvoci,
}

impl Dialect {
    pub(super) fn options(self) -> Options {
        let gfm = Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM;
        match self {
            Self::Plain => gfm,
            Self::Bundle => gfm | Options::ENABLE_WIKILINKS,
            Self::Fvoci => gfm | Options::ENABLE_MATH | Options::ENABLE_WIKILINKS,
        }
    }
}

impl Converter<'_> {
    /// Resolves an Obsidian/Markdown `[[Target]]` or `[[Target|Alias]]` wikilink during
    /// external bundle imports, degrading unresolved links to plain display text with a
    /// bounded [`ImportWarningCode::UnresolvedReference`] notice.
    pub(super) fn finish_external_wikilink(
        &mut self,
        dest: &str,
        inlines: Vec<InlineItem>,
    ) -> Result<(), AppError> {
        match self.resolver.resolve_wikilink(dest) {
            ResolvedTarget::InternalReference { block_id } if is_id(&block_id) => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::Node(BodyNode(
                    json!({"type": "reference", "attrs": {"id": block_id}}),
                )))
            }
            ResolvedTarget::LocalImage { file_id } => {
                let alt = collect_plain_text(&inlines);
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(image_node(&file_id, &alt)))
            }
            ResolvedTarget::LocalFile { file_id } if self.context == BodyContext::Document => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(BodyNode(
                    json!({"type": "file", "attrs": {"fileId": file_id}}),
                )))
            }
            _ => {
                self.note(
                    ImportWarningCode::UnresolvedReference,
                    format!("unresolved wikilink target: {}", truncate_chars(dest, 120)),
                );
                for item in inlines {
                    self.push_inline(item)?;
                }
                Ok(())
            }
        }
    }

    /// A formula: in a block of its own for `blockMath`, read where a text would be
    /// otherwise; one that says nothing is left out.
    pub(super) fn push_math(&mut self, kind: &str, latex: &str) -> Result<(), AppError> {
        // A formula of its own block may stand on lines between its marks.
        let latex = if kind == "blockMath" {
            latex.trim_matches('\n')
        } else {
            latex
        };
        if latex.trim().is_empty() {
            return Ok(());
        }
        self.bump_text_bytes(latex.len())?;
        self.bump_raw_inline()?;
        self.bump_nodes(1)?;
        let node = BodyNode(json!({"type": kind, "attrs": {"latex": latex}}));
        self.push_inline(if kind == "blockMath" {
            InlineItem::BlockBreak(node)
        } else {
            InlineItem::Node(node)
        })
    }

    /// Takes the `@` before a mention (`@[name](fvoci-user://id)`) off the text it ends.
    pub(super) fn drop_mention_sign(&mut self) {
        let Some(
            Frame::Paragraph(inlines)
            | Frame::Heading { inlines, .. }
            | Frame::TableCell(inlines)
            | Frame::Link { inlines, .. }
            | Frame::ListItem {
                pending_inlines: inlines,
                ..
            },
        ) = self.frames.last_mut()
        else {
            return;
        };
        let Some(InlineItem::Node(node)) = inlines.last_mut() else {
            return;
        };
        let Some(text) = node.0.get("text").and_then(Value::as_str) else {
            return;
        };
        let Some(kept) = text.strip_suffix('@').map(str::to_owned) else {
            return;
        };
        if kept.is_empty() {
            inlines.pop();
        } else {
            node.0["text"] = Value::String(kept);
        }
    }
}

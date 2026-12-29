//! What the converter makes as an element ends: the block or the inline it finishes, and
//! where what it holds is pushed.

use fvoci_model::{BodyNode, is_id};
use serde_json::{Map, Value, json};

use super::super::markdown_nodes::{
    InlineItem, apply_link_mark, collect_plain_text, image_node, merge_text_nodes,
    partition_inlines, prepend_prefix_to_first_paragraph, text_node_with_marks,
};
use super::super::summary::{ImportWarningCode, truncate_chars};
use super::fvoci::Dialect;
use super::{
    BodyContext, Converter, Frame, ListItemDraft, MarkdownBlocks, ResolvedTarget, is_allowed_href,
};
use crate::error::AppError;

impl Converter<'_> {
    pub(super) fn finish_paragraph(&mut self) -> Result<(), AppError> {
        let Some(Frame::Paragraph(inlines)) = self.frames.pop() else {
            return Ok(());
        };
        let inlines = self.finish_run(inlines);
        for block in self.split_inlines_to_blocks(inlines)? {
            self.push_block(block);
        }
        Ok(())
    }

    pub(super) fn finish_heading(&mut self) -> Result<(), AppError> {
        let Some(Frame::Heading { level, inlines }) = self.frames.pop() else {
            return Ok(());
        };
        let (inline_nodes, extra_blocks) = partition_inlines(self.finish_run(inlines));
        let merged = merge_text_nodes(inline_nodes);
        self.bump_nodes(1 + merged.len())?;
        let mut node = Map::new();
        node.insert("type".to_owned(), json!("heading"));
        node.insert("attrs".to_owned(), json!({"level": level}));
        if !merged.is_empty() {
            node.insert("content".to_owned(), json!(merged));
        }
        self.push_block(Value::Object(node));
        for extra in extra_blocks {
            self.bump_nodes(1)?;
            self.push_block(extra);
        }
        Ok(())
    }

    pub(in crate::app::import) fn finish_blockquote(&mut self) -> Result<(), AppError> {
        self.leave_container();
        let Some(Frame::BlockQuote(blocks)) = self.frames.pop() else {
            return Ok(());
        };
        if !blocks.is_empty() {
            self.bump_nodes(1)?;
            self.push_block(json!({"type": "blockquote", "content": blocks}));
        }
        Ok(())
    }

    pub(super) fn finish_code_block(&mut self) -> Result<(), AppError> {
        let Some(Frame::CodeBlock { language, mut text }) = self.frames.pop() else {
            return Ok(());
        };
        if text.ends_with('\n') {
            text.pop();
        }
        self.bump_nodes(if text.is_empty() { 1 } else { 2 })?;
        let mut node = Map::new();
        node.insert("type".to_owned(), json!("codeBlock"));
        if let Some(language) = language {
            node.insert("attrs".to_owned(), json!({"language": language}));
        }
        if !text.is_empty() {
            node.insert(
                "content".to_owned(),
                json!([{"type": "text", "text": text}]),
            );
        }
        self.push_block(Value::Object(node));
        Ok(())
    }

    pub(super) fn finish_list_item(&mut self) -> Result<(), AppError> {
        self.leave_container();
        self.flush_list_item_inlines()?;
        let Some(Frame::ListItem {
            task, mut blocks, ..
        }) = self.frames.pop()
        else {
            return Ok(());
        };
        if blocks
            .first()
            .and_then(|node| node.0.get("type"))
            .and_then(Value::as_str)
            != Some("paragraph")
        {
            self.bump_nodes(1)?;
            blocks.insert(0, BodyNode(json!({"type": "paragraph"})));
        }
        if let Some(Frame::List { items, .. }) = self.frames.last_mut() {
            items.push(ListItemDraft { task, blocks });
        }
        Ok(())
    }

    pub(super) fn finish_list(&mut self) -> Result<(), AppError> {
        self.leave_container();
        let Some(Frame::List {
            ordered_start,
            items,
        }) = self.frames.pop()
        else {
            return Ok(());
        };
        if items.is_empty() {
            return Ok(());
        }
        let task_count = items.iter().filter(|item| item.task.is_some()).count();
        if task_count == items.len() {
            if ordered_start.is_some() {
                self.note(
                    ImportWarningCode::MarkdownDegraded,
                    "ordered task list converted to task list without numbering",
                );
            }
            self.bump_nodes(1 + items.len())?;
            let content: Vec<Value> = items
                .into_iter()
                .map(|item| {
                    json!({
                        "type": "taskItem",
                        "attrs": {"checked": item.task.unwrap_or(false)},
                        "content": item.blocks,
                    })
                })
                .collect();
            self.push_block(json!({"type": "taskList", "content": content}));
            return Ok(());
        }
        if task_count > 0 {
            self.note(
                ImportWarningCode::MarkdownDegraded,
                "mixed task and regular list converted to plain list",
            );
        }
        self.bump_nodes(1 + items.len())?;
        let content: Vec<Value> = items
            .into_iter()
            .map(|mut item| {
                if let Some(checked) = item.task {
                    prepend_prefix_to_first_paragraph(
                        &mut item.blocks,
                        if checked { "[x] " } else { "[ ] " },
                    );
                }
                json!({"type": "listItem", "content": item.blocks})
            })
            .collect();
        let list_node = match ordered_start {
            Some(start) => {
                let clamped = i32::try_from(start.min(1_000_000_000)).unwrap_or(1);
                json!({"type": "orderedList", "attrs": {"start": clamped}, "content": content})
            }
            None => json!({"type": "bulletList", "content": content}),
        };
        self.push_block(list_node);
        Ok(())
    }

    pub(super) fn finish_link(&mut self) -> Result<(), AppError> {
        let Some(Frame::Link {
            dest,
            title_dropped,
            wiki,
            inlines,
        }) = self.frames.pop()
        else {
            return Ok(());
        };
        if wiki && self.dialect != Dialect::Bundle && !is_id(&dest) {
            let text = self.finish_as_text(&inlines);
            return self.push_text(&format!("[[{text}]]"));
        }
        let inlines = self.finish_run(inlines);
        if wiki && self.dialect == Dialect::Bundle {
            return self.finish_external_wikilink(&dest, inlines);
        }
        if title_dropped {
            self.note(
                ImportWarningCode::MarkdownDegraded,
                "link title tooltip dropped",
            );
        }
        match self.resolver.resolve_link(&dest) {
            ResolvedTarget::InternalReference { block_id } if is_id(&block_id) => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::Node(BodyNode(
                    json!({"type": "reference", "attrs": {"id": block_id}}),
                )))?;
            }
            ResolvedTarget::LocalFile { file_id } if self.context == BodyContext::Document => {
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(BodyNode(
                    json!({"type": "file", "attrs": {"fileId": file_id}}),
                )))?;
            }
            ResolvedTarget::Mention { user_id } => {
                self.drop_mention_sign();
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::Node(BodyNode(
                    json!({"type": "mention", "attrs": {"userId": user_id}}),
                )))?;
            }
            ResolvedTarget::LocalFile { .. } => {
                self.note(
                    ImportWarningCode::MarkdownDegraded,
                    "file attachment links in comments rendered as plain text",
                );
                for item in inlines {
                    self.push_inline(item)?;
                }
            }
            ResolvedTarget::LocalImage { file_id } => {
                let alt = collect_plain_text(&inlines);
                self.bump_nodes(1)?;
                self.push_inline(InlineItem::BlockBreak(image_node(&file_id, &alt)))?;
            }
            ResolvedTarget::MissingLocal => {
                self.note(
                    ImportWarningCode::MissingLocalAsset,
                    format!(
                        "linked local file not found in bundle: {}",
                        truncate_chars(&dest, 120)
                    ),
                );
                for item in inlines {
                    self.push_inline(item)?;
                }
            }
            ResolvedTarget::ExternalUrl | ResolvedTarget::InternalReference { .. } => {
                if is_allowed_href(&dest) {
                    for item in inlines {
                        self.push_inline(apply_link_mark(item, &dest))?;
                    }
                } else {
                    self.note(
                        ImportWarningCode::MarkdownDegraded,
                        "link with disallowed URL scheme dropped",
                    );
                    for item in inlines {
                        self.push_inline(item)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn push_text(&mut self, text: &str) -> Result<(), AppError> {
        if text.is_empty() {
            return Ok(());
        }
        self.bump_text_bytes(text.len())?;
        match self.frames.last_mut() {
            Some(Frame::CodeBlock { text: buf, .. }) => {
                buf.push_str(text);
                return Ok(());
            }
            Some(Frame::Image { alt, .. }) => {
                alt.push_str(text);
                return Ok(());
            }
            _ => {}
        }
        self.bump_raw_inline()?;
        let node = text_node_with_marks(text, self.mark_counts);
        self.push_inline(InlineItem::Node(node))
    }

    pub(super) fn push_inline_code(&mut self, code: &str) -> Result<(), AppError> {
        if code.is_empty() {
            return Ok(());
        }
        self.bump_text_bytes(code.len())?;
        if let Some(Frame::Image { alt, .. }) = self.frames.last_mut() {
            alt.push_str(code);
            return Ok(());
        }
        self.bump_raw_inline()?;
        if self.mark_counts.iter().any(|&count| count > 0) {
            self.note(
                ImportWarningCode::MarkdownDegraded,
                "formatting marks combined with inline code dropped",
            );
        }
        self.push_inline(InlineItem::Node(BodyNode(json!({
            "type": "text",
            "text": code,
            "marks": [{"type": "code"}],
        }))))
    }

    pub(super) fn push_break(&mut self) -> Result<(), AppError> {
        if matches!(self.frames.last(), Some(Frame::CodeBlock { .. })) {
            self.bump_text_bytes(1)?;
            if let Some(Frame::CodeBlock { text, .. }) = self.frames.last_mut() {
                text.push('\n');
            }
            return Ok(());
        }
        if matches!(self.frames.last(), Some(Frame::Image { .. })) {
            self.bump_text_bytes(1)?;
            if let Some(Frame::Image { alt, .. }) = self.frames.last_mut() {
                alt.push(' ');
            }
            return Ok(());
        }
        self.bump_nodes(1)?;
        self.push_inline(InlineItem::Node(BodyNode(json!({"type": "hardBreak"}))))
    }

    pub(super) fn push_inline(&mut self, item: InlineItem) -> Result<(), AppError> {
        if matches!(
            self.frames.last(),
            Some(
                Frame::Root(_)
                    | Frame::BlockQuote(_)
                    | Frame::Callout { .. }
                    | Frame::Details { .. }
            )
        ) {
            let added = match &item {
                InlineItem::BlockBreak(_) => 1,
                InlineItem::Node(_) => 2,
            };
            self.bump_nodes(added)?;
        }
        if let Some(run) = self.run() {
            run.push(item);
            return Ok(());
        }
        if let Some(
            Frame::Root(blocks)
            | Frame::BlockQuote(blocks)
            | Frame::Callout { blocks, .. }
            | Frame::Details { blocks, .. },
        ) = self.frames.last_mut()
        {
            blocks.push(match item {
                InlineItem::BlockBreak(block) => block,
                InlineItem::Node(node) => BodyNode(json!({"type": "paragraph", "content": [node]})),
            });
        }
        Ok(())
    }

    pub(super) fn push_block(&mut self, block: impl Into<BodyNode>) {
        if let Some(
            Frame::Root(blocks)
            | Frame::BlockQuote(blocks)
            | Frame::Callout { blocks, .. }
            | Frame::Details { blocks, .. }
            | Frame::ListItem { blocks, .. },
        ) = self.frames.last_mut()
        {
            blocks.push(block.into());
        }
    }

    pub(super) fn flush_list_item_inlines(&mut self) -> Result<(), AppError> {
        let pending = match self.frames.last_mut() {
            Some(Frame::ListItem {
                pending_inlines, ..
            }) if !pending_inlines.is_empty() => std::mem::take(pending_inlines),
            _ => return Ok(()),
        };
        let pending = self.finish_run(pending);
        let blocks = self.split_inlines_to_blocks(pending)?;
        if let Some(Frame::ListItem {
            blocks: item_blocks,
            ..
        }) = self.frames.last_mut()
        {
            item_blocks.extend(blocks);
        }
        Ok(())
    }

    pub(super) fn split_inlines_to_blocks(
        &mut self,
        inlines: Vec<InlineItem>,
    ) -> Result<Vec<BodyNode>, AppError> {
        let mut blocks = Vec::new();
        let mut current: Vec<BodyNode> = Vec::new();
        for item in inlines {
            match item {
                InlineItem::Node(node) => current.push(node),
                InlineItem::BlockBreak(block) => {
                    if !current.is_empty() {
                        let merged = merge_text_nodes(std::mem::take(&mut current));
                        if !merged.is_empty() {
                            self.bump_nodes(1 + merged.len())?;
                            blocks.push(BodyNode(json!({"type": "paragraph", "content": merged})));
                        }
                    }
                    blocks.push(block);
                }
            }
        }
        if !current.is_empty() {
            let merged = merge_text_nodes(current);
            if !merged.is_empty() {
                self.bump_nodes(1 + merged.len())?;
                blocks.push(BodyNode(json!({"type": "paragraph", "content": merged})));
            }
        }
        Ok(blocks)
    }

    pub(super) fn finish(mut self) -> Result<MarkdownBlocks, AppError> {
        self.close_toggles()?;
        if let Some(Frame::Root(nodes)) = self.frames.drain(..).next() {
            Ok(MarkdownBlocks {
                nodes,
                notices: self.notices,
            })
        } else {
            Err(AppError::internal("markdown converter lost root frame"))
        }
    }
}

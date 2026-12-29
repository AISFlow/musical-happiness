//! Server-side `CommonMark` + GFM to fvoci [`Body`](fvoci_model::Body) converter.
//!
//! Converts Markdown text from Trello cards/comments and Notion pages into `ProseMirror`
//! JSON documents validated against [`Body::parse`](fvoci_model::Body::parse) (and
//! therefore the allowlist in `fvoci_model::allowlist`). Never fetches remote URLs:
//! external image URLs become plain links, disallowed link schemes drop their target, and
//! local images or files are emitted only when an [`AssetResolver`] confirms they exist
//! inside the uploaded bundle.

use fvoci_model::{BODY_MAX_BYTES, BODY_MAX_NODES, BodyNode};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Parser, Tag, TagEnd};
use serde_json::json;

pub(crate) use super::markdown_nodes::{
    AssetResolver, BodyContext, ExternalOnlyResolver, MarkdownBlocks, MarkdownNotice,
    ResolvedTarget, blocks_to_body, is_allowed_href, linked_text_node, text_heading,
    text_paragraph,
};
use super::markdown_nodes::{
    InlineItem, collect_plain_text, heading_level_num, image_node, is_valid_language,
    merge_text_nodes, partition_inlines,
};
use super::summary::ImportWarningCode;
use crate::error::AppError;

mod finish;
mod fvoci;
mod image;
mod marks;
mod table;
mod toggles;
use fvoci::Dialect;
pub(crate) use fvoci::{fvoci_markdown_to_blocks, markdown_to_blocks_with_wikilinks};
use marks::InlineRun;

/// Early cap on raw inline/cell items before merging to prevent unbounded vector growth.
const MAX_RAW_INLINES: usize = BODY_MAX_NODES * 4;

/// Index slots inside [`Converter::mark_counts`].
const MARK_BOLD: usize = 0;
const MARK_ITALIC: usize = 1;
const MARK_STRIKE: usize = 2;

/// Converts Markdown into fvoci `ProseMirror` block nodes under strict depth and node limits.
///
/// # Errors
///
/// Returns a 400 error if the Markdown contains U+0000, nests deeper than `max_depth`,
/// or produces more than [`BODY_MAX_NODES`] nodes, and a 413 error if accumulated text
/// exceeds [`BODY_MAX_BYTES`].
pub(crate) fn markdown_to_blocks(
    markdown: &str,
    context: BodyContext,
    max_depth: usize,
    resolver: &mut dyn AssetResolver,
) -> Result<MarkdownBlocks, AppError> {
    convert(markdown, context, max_depth, resolver, Dialect::Plain)
}

fn convert(
    markdown: &str,
    context: BodyContext,
    max_depth: usize,
    resolver: &mut dyn AssetResolver,
    dialect: Dialect,
) -> Result<MarkdownBlocks, AppError> {
    if markdown.contains('\0') {
        return Err(AppError::bad_request(
            "markdown content contains U+0000 character",
        ));
    }
    let clean = markdown.strip_prefix('\u{FEFF}').unwrap_or(markdown);
    let parser = Parser::new_ext(clean, dialect.options());
    let mut state = Converter::new(context, max_depth, resolver, dialect);
    for event in parser {
        state.handle(event)?;
    }
    state.finish()
}

/// One completed item of a Markdown list before deciding `taskList` vs `bulletList`/`orderedList`.
#[derive(Debug)]
struct ListItemDraft {
    task: Option<bool>,
    blocks: Vec<BodyNode>,
}

/// One completed row of a Markdown table.
#[derive(Debug)]
struct TableRowDraft {
    is_header: bool,
    cells: Vec<Vec<InlineItem>>,
}

/// Open block or inline frame on the iterative converter stack.
#[derive(Debug)]
enum Frame {
    Root(Vec<BodyNode>),
    Paragraph(InlineRun),
    Heading {
        level: u8,
        inlines: InlineRun,
    },
    BlockQuote(Vec<BodyNode>),
    /// A GitHub alert where a callout may stand, of its tone.
    Callout {
        tone: &'static str,
        blocks: Vec<BodyNode>,
    },
    /// The lines of a block of HTML, read when it ends ([`toggles`]).
    Html(String),
    /// A toggle opened by `<details>`: `kept` where a toggle may stand, its summary
    /// once read, and the blocks it hides. One that is not kept is read as its parts.
    Details {
        kept: bool,
        summary: Option<Vec<BodyNode>>,
        blocks: Vec<BodyNode>,
    },
    CodeBlock {
        language: Option<String>,
        text: String,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<ListItemDraft>,
    },
    ListItem {
        task: Option<bool>,
        blocks: Vec<BodyNode>,
        pending_inlines: InlineRun,
    },
    Table {
        has_alignment: bool,
        rows: Vec<TableRowDraft>,
    },
    TableRow {
        is_header: bool,
        cells: Vec<Vec<InlineItem>>,
    },
    TableCell(InlineRun),
    Link {
        dest: String,
        title_dropped: bool,
        /// Written `[[…]]` (fvoci's dialect): text as written unless it names a block.
        wiki: bool,
        inlines: InlineRun,
    },
    Image {
        dest: String,
        alt: String,
        /// Written `![[…]]` (fvoci's dialect): a transclusion, unless it names no block.
        wiki: bool,
    },
}

struct Converter<'r> {
    context: BodyContext,
    /// What the Markdown is read as, for the summary of a toggle too.
    dialect: Dialect,
    max_depth: usize,
    container_depth: usize,
    node_count: usize,
    raw_inlines: usize,
    text_bytes: usize,
    frames: Vec<Frame>,
    mark_counts: [usize; 3],
    notices: Vec<MarkdownNotice>,
    resolver: &'r mut dyn AssetResolver,
}

impl<'r> Converter<'r> {
    fn new(
        context: BodyContext,
        max_depth: usize,
        resolver: &'r mut dyn AssetResolver,
        dialect: Dialect,
    ) -> Self {
        Self {
            context,
            dialect,
            max_depth,
            container_depth: 0,
            node_count: 1, // Count the root `doc` node.
            raw_inlines: 0,
            text_bytes: 0,
            frames: vec![Frame::Root(Vec::new())],
            mark_counts: [0; 3],
            notices: Vec::new(),
            resolver,
        }
    }

    fn bump_nodes(&mut self, added: usize) -> Result<(), AppError> {
        self.node_count = self.node_count.saturating_add(added);
        if self.node_count > BODY_MAX_NODES {
            return Err(AppError::bad_request(format_args!(
                "markdown document exceeds maximum of {BODY_MAX_NODES} nodes"
            )));
        }
        Ok(())
    }

    fn bump_text_bytes(&mut self, added: usize) -> Result<(), AppError> {
        self.text_bytes = self.text_bytes.saturating_add(added);
        if self.text_bytes > BODY_MAX_BYTES {
            return Err(AppError::too_large(
                format_args!("markdown document exceeds maximum of {BODY_MAX_BYTES} bytes"),
                u64::try_from(BODY_MAX_BYTES).unwrap_or(u64::MAX),
            ));
        }
        Ok(())
    }

    fn bump_raw_inline(&mut self) -> Result<(), AppError> {
        self.raw_inlines = self.raw_inlines.saturating_add(1);
        if self.raw_inlines > MAX_RAW_INLINES {
            return Err(AppError::bad_request(format_args!(
                "markdown document exceeds maximum of {BODY_MAX_NODES} nodes"
            )));
        }
        Ok(())
    }

    fn push_frame(&mut self, frame: Frame) -> Result<(), AppError> {
        let max_frames = self.max_depth.saturating_add(16);
        if self.frames.len() >= max_frames {
            return Err(AppError::bad_request(format_args!(
                "markdown nesting depth exceeds {} levels",
                self.max_depth
            )));
        }
        self.frames.push(frame);
        Ok(())
    }

    fn enter_container(&mut self) -> Result<(), AppError> {
        self.container_depth = self.container_depth.saturating_add(1);
        if self.container_depth > self.max_depth {
            return Err(AppError::bad_request(format_args!(
                "markdown nesting depth exceeds {} levels",
                self.max_depth
            )));
        }
        Ok(())
    }

    fn leave_container(&mut self) {
        self.container_depth = self.container_depth.saturating_sub(1);
    }

    fn note(&mut self, code: ImportWarningCode, reason: impl Into<String>) {
        if self.notices.len() < 64 {
            self.notices.push(MarkdownNotice {
                code,
                reason: reason.into(),
            });
        }
    }

    fn handle(&mut self, event: Event<'_>) -> Result<(), AppError> {
        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(text) => self.push_text(&text),
            Event::Code(code) => self.push_inline_code(&code),
            Event::SoftBreak | Event::HardBreak => self.push_break(),
            Event::Rule => {
                self.bump_nodes(1)?;
                self.flush_list_item_inlines()?;
                self.push_block(json!({"type": "horizontalRule"}));
                Ok(())
            }
            Event::Html(html) if matches!(self.frames.last(), Some(Frame::Html(_))) => {
                if let Some(Frame::Html(lines)) = self.frames.last_mut() {
                    lines.push_str(&html);
                }
                Ok(())
            }
            Event::Html(html) | Event::InlineHtml(html) => self.push_html(html.trim()),
            Event::TaskListMarker(checked) => {
                if let Some(Frame::ListItem { task, .. }) = self.frames.last_mut() {
                    *task = Some(checked);
                }
                Ok(())
            }
            Event::InlineMath(latex) => self.push_math("inlineMath", &latex),
            Event::DisplayMath(latex) => self.push_math("blockMath", &latex),
            Event::FootnoteReference(_) => Ok(()),
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>) -> Result<(), AppError> {
        match tag {
            Tag::Paragraph => {
                self.flush_list_item_inlines()?;
                self.push_frame(Frame::Paragraph(InlineRun::default()))?;
            }
            Tag::Heading { level, .. } => self.start_heading(level)?,
            Tag::BlockQuote(kind) => self.start_quote(kind)?,
            Tag::HtmlBlock => self.push_frame(Frame::Html(String::new()))?,
            Tag::CodeBlock(kind) => self.start_code_block(kind)?,
            Tag::List(start) => {
                self.enter_container()?;
                self.flush_list_item_inlines()?;
                self.push_frame(Frame::List {
                    ordered_start: start,
                    items: Vec::new(),
                })?;
            }
            Tag::Item => {
                self.enter_container()?;
                self.push_frame(Frame::ListItem {
                    task: None,
                    blocks: Vec::new(),
                    pending_inlines: InlineRun::default(),
                })?;
            }
            Tag::Table(alignments) => {
                self.enter_container()?;
                self.flush_list_item_inlines()?;
                let has_alignment = alignments
                    .iter()
                    .any(|align| !matches!(align, pulldown_cmark::Alignment::None));
                self.push_frame(Frame::Table {
                    has_alignment,
                    rows: Vec::new(),
                })?;
            }
            Tag::TableHead | Tag::TableRow => {
                self.bump_raw_inline()?;
                self.push_frame(Frame::TableRow {
                    is_header: matches!(tag, Tag::TableHead),
                    cells: Vec::new(),
                })?;
            }
            Tag::TableCell => {
                self.bump_raw_inline()?;
                self.push_frame(Frame::TableCell(InlineRun::default()))?;
            }
            Tag::Emphasis => self.enter_emphasis(MARK_ITALIC),
            Tag::Strong => self.enter_emphasis(MARK_BOLD),
            Tag::Strikethrough => self.enter_emphasis(MARK_STRIKE),
            Tag::Link {
                link_type,
                dest_url,
                title,
                ..
            } => self.push_frame(Frame::Link {
                dest: dest_url.into_string(),
                title_dropped: !title.is_empty(),
                wiki: matches!(link_type, LinkType::WikiLink { .. }),
                inlines: InlineRun::default(),
            })?,
            Tag::Image {
                link_type,
                dest_url,
                ..
            } => self.push_frame(Frame::Image {
                dest: dest_url.into_string(),
                alt: String::new(),
                wiki: matches!(link_type, LinkType::WikiLink { .. }),
            })?,
            _ => {}
        }
        Ok(())
    }

    fn start_heading(&mut self, level: HeadingLevel) -> Result<(), AppError> {
        self.flush_list_item_inlines()?;
        let raw = heading_level_num(level);
        if raw > 3 {
            self.note(
                ImportWarningCode::MarkdownDegraded,
                "heading level 4-6 clamped to level 3",
            );
        }
        self.push_frame(Frame::Heading {
            level: raw.min(3),
            inlines: InlineRun::default(),
        })
    }

    fn start_code_block(&mut self, kind: CodeBlockKind<'_>) -> Result<(), AppError> {
        self.flush_list_item_inlines()?;
        let language = match kind {
            CodeBlockKind::Fenced(info) => {
                let tag = info.split_whitespace().next().unwrap_or("");
                if tag.is_empty() {
                    None
                } else if is_valid_language(tag) {
                    Some(tag.to_owned())
                } else {
                    self.note(
                        ImportWarningCode::MarkdownDegraded,
                        "unsupported code block language dropped",
                    );
                    None
                }
            }
            CodeBlockKind::Indented => None,
        };
        self.push_frame(Frame::CodeBlock {
            language,
            text: String::new(),
        })
    }

    fn end_tag(&mut self, tag: TagEnd) -> Result<(), AppError> {
        match tag {
            TagEnd::Paragraph => self.finish_paragraph()?,
            TagEnd::Heading(_) => self.finish_heading()?,
            TagEnd::BlockQuote(_) => self.finish_quote()?,
            TagEnd::HtmlBlock => self.finish_html()?,
            TagEnd::CodeBlock => self.finish_code_block()?,
            TagEnd::List(_) => self.finish_list()?,
            TagEnd::Item => {
                self.close_toggles()?;
                self.finish_list_item()?;
            }
            TagEnd::Table => self.finish_table()?,
            TagEnd::TableHead | TagEnd::TableRow => self.finish_table_row(),
            TagEnd::TableCell => self.finish_table_cell(),
            TagEnd::Emphasis => self.leave_emphasis(MARK_ITALIC),
            TagEnd::Strong => self.leave_emphasis(MARK_BOLD),
            TagEnd::Strikethrough => self.leave_emphasis(MARK_STRIKE),
            TagEnd::Link => self.finish_link()?,
            TagEnd::Image => self.finish_image()?,
            _ => {}
        }
        Ok(())
    }
}

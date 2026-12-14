//! A cartridge's course built from its outline: a chapter as a title, a unit's body as
//! the Markdown of its page, quiz, link or discussion with the files it shows, each file
//! staged once.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use fvoci_model::{
    Block, BlockType, Body, CONTAINER_TITLE_MAX_CHARS, Container, ContainerKind,
    ContainerVisibility, JsonMap, PAGE_ORDER_FIELD, new_id, order_between,
};
use serde_json::Value;

use super::qti::{QuizText, quiz_markdown, read_quiz};
use super::sources::{
    AssetsResolver, Entries, LinkOrTopic, StagedAssets, dir_of, escape_html, is_image,
    local_target, name_of, read_link_or_topic,
};
use super::{MAX_UNIT_MARKDOWN_CHARS, Planned, Source};
use crate::app::import::bundle_stream::parse_timeout_error;
use crate::app::import::markdown::{BodyContext, blocks_to_body, markdown_to_blocks};
use crate::app::import::markdown_nodes::BodyBudget;
use crate::app::import::staged::StagedContainer;
use crate::app::import::summary::{ImportSummary, ImportWarningCode, truncate_with_warning};
use crate::app::reader::html_to_markdown;
use crate::error::AppError;

/// What the units of one course are written with: the cartridge's entries and texts,
/// the files staged so far and the bodies' budget.
struct UnitWriter<'a> {
    entries: &'a Entries,
    texts: &'a [Option<String>],
    max_file_bytes: u64,
    max_depth: usize,
    deadline: Instant,
    assets: StagedAssets,
    budget: BodyBudget,
}

impl UnitWriter<'_> {
    /// The body of a unit: its source's Markdown as blocks, charged to the course's
    /// budget; `None`, with a notice, for a page that does not convert.
    fn body(
        &mut self,
        title: &str,
        source: &Source,
        attachments: &[usize],
        summary: &mut ImportSummary,
    ) -> Result<Option<Body>, AppError> {
        let markdown = unit_markdown(
            self.entries,
            source,
            attachments,
            self.texts,
            self.deadline,
            summary,
            title,
        );
        let mut resolver = AssetsResolver {
            entries: self.entries,
            assets: &mut self.assets,
            max_file_bytes: self.max_file_bytes,
        };
        let converted = markdown_to_blocks(
            &markdown,
            BodyContext::Document,
            self.max_depth,
            &mut resolver,
        )
        .and_then(|converted| {
            for notice in converted.notices {
                summary.push_warning(notice.code, title, notice.reason);
            }
            blocks_to_body(converted.nodes)
        });
        let body = converted.unwrap_or_else(|error| {
            summary.push_warning(
                ImportWarningCode::ContentTruncated,
                title,
                format!("imported without its page: {error}"),
            );
            None
        });
        self.budget.charge(body.as_ref())?;
        Ok(body)
    }
}

/// The order key after `last`, kept as the new last.
fn next_order(last: &mut Option<String>) -> String {
    let order = order_between(last.as_deref(), None).unwrap_or_else(|_| "V".to_owned());
    *last = Some(order.clone());
    order
}

/// Builds the course and its chapters and units from the plan.
pub(super) fn build_course(
    entries: &Entries,
    plan: Vec<Planned>,
    texts: &[Option<String>],
    title: &str,
    (max_file_bytes, max_depth, parse_timeout): (u64, usize, Duration),
    deadline: Instant,
    summary: &mut ImportSummary,
) -> Result<StagedContainer, AppError> {
    let course_id = new_id();
    let mut writer = UnitWriter {
        entries,
        texts,
        max_file_bytes,
        max_depth,
        deadline,
        assets: StagedAssets::default(),
        budget: BodyBudget::default(),
    };
    let mut blocks: Vec<Block> = Vec::new();
    let (mut chapter, mut last_top, mut last_inner) =
        (String::new(), None::<String>, None::<String>);
    for planned in plan {
        if Instant::now() >= deadline {
            return Err(parse_timeout_error(parse_timeout));
        }
        match planned {
            Planned::Chapter(title) => {
                chapter = new_id();
                last_inner = None;
                let order = next_order(&mut last_top);
                let block = unit_block(&chapter, &course_id, "", BlockType::Chapter, title, order);
                blocks.push(block);
            }
            Planned::Unit {
                title,
                source,
                in_chapter,
                attachments,
            } => {
                let body = writer.body(&title, &source, &attachments, summary)?;
                let (parent, order) = if in_chapter {
                    (chapter.as_str(), next_order(&mut last_inner))
                } else {
                    ("", next_order(&mut last_top))
                };
                let mut block =
                    unit_block(&new_id(), &course_id, parent, BlockType::Unit, title, order);
                block.body = body;
                blocks.push(block);
            }
        }
    }
    // The last unit's page may have been cut short by the deadline: no course of it.
    if Instant::now() >= deadline {
        return Err(parse_timeout_error(parse_timeout));
    }
    for (path, reason) in std::mem::take(&mut writer.assets.left_out) {
        summary.push_skipped(ImportWarningCode::UnsupportedEntrySkipped, path, reason);
    }
    let title = truncate_with_warning(title, CONTAINER_TITLE_MAX_CHARS, "title", summary);
    let container = Container {
        id: course_id,
        kind: ContainerKind::Course,
        visibility: ContainerVisibility::Private,
        title,
        ..Container::default()
    };
    Ok(StagedContainer {
        container,
        blocks,
        files: writer.assets.files,
    })
}

fn unit_block(
    id: &str,
    course_id: &str,
    parent: &str,
    block_type: BlockType,
    title: String,
    order: String,
) -> Block {
    let mut fields = JsonMap::new();
    fields.insert(PAGE_ORDER_FIELD.to_owned(), Value::String(order));
    Block {
        id: id.to_owned(),
        container_id: course_id.to_owned(),
        parent_id: parent.to_owned(),
        block_type,
        title,
        fields,
        ..Block::default()
    }
}

/// The Markdown of a unit: its source written as the reader writes a page, then the
/// files its resource depends on that the page does not show already.
fn unit_markdown(
    entries: &Entries,
    source: &Source,
    attachments: &[usize],
    texts: &[Option<String>],
    deadline: Instant,
    summary: &mut ImportSummary,
    title: &str,
) -> String {
    let named = RefCell::new(BTreeSet::new());
    let page_dir = match source {
        Source::Page(e) | Source::Quiz(e) | Source::LinkOrTopic(e) => {
            dir_of(&entries.list[*e].path)
        }
        Source::File(_) | Source::CourseFiles(_) => "",
    };
    let hook = local_target(entries, page_dir, &named);
    let write = |html: &str| html_to_markdown(html, deadline, MAX_UNIT_MARKDOWN_CHARS, &hook);
    let text_of = |e: &usize| texts.get(*e).and_then(Option::as_deref);
    let mut parts = Vec::new();
    match source {
        Source::Page(e) => parts.extend(text_of(e).map(&write)),
        Source::Quiz(e) => match text_of(e).map(|text| read_quiz(text.as_bytes())) {
            Some(Ok(quiz)) => {
                if quiz.left_out > 0 {
                    summary.push_skipped(
                        ImportWarningCode::ContentTruncated,
                        title,
                        format!("{} questions past the cap", quiz.left_out),
                    );
                }
                let render = |text: &QuizText| {
                    let html = if text.html {
                        text.text.clone()
                    } else {
                        escape_html(&text.text)
                    };
                    write(&html)
                };
                parts.push(quiz_markdown(&quiz, &render));
            }
            Some(Err(error)) => summary.push_skipped(
                ImportWarningCode::UnsupportedEntrySkipped,
                title,
                error.to_string(),
            ),
            None => {}
        },
        Source::LinkOrTopic(e) => {
            match text_of(e).map(|text| read_link_or_topic(text.as_bytes())) {
                Some(Ok(read)) => parts.push(link_or_topic_markdown(&read, &write)),
                Some(Err(error)) => summary.push_skipped(
                    ImportWarningCode::UnsupportedEntrySkipped,
                    title,
                    error.to_string(),
                ),
                None => {}
            }
        }
        Source::File(e) => parts.push(write(&file_html(&entries.list[*e].path))),
        Source::CourseFiles(files) => {
            parts.extend(
                files
                    .iter()
                    .map(|e| write(&file_html(&entries.list[*e].path))),
            );
        }
    }
    let shown = named.borrow().clone();
    for e in attachments.iter().filter(|e| !shown.contains(e)) {
        parts.push(write(&file_html(&entries.list[*e].path)));
    }
    parts.retain(|part| !part.trim().is_empty());
    parts.join("\n\n")
}

/// The HTML showing the bundle file at `path`, by an address that escapes what would
/// read otherwise (`Lab #1.pdf`, `50%.pdf`).
fn file_html(path: &str) -> String {
    address_html(&address_of(path), name_of(path))
}

/// The HTML showing the file at `address`, named `name`: an image, or a link to it.
fn address_html(address: &str, name: &str) -> String {
    let (attr, image, name) = (escape_html(address), is_image(name), escape_html(name));
    if image {
        format!("<p><img src=\"{attr}\" alt=\"{name}\"></p>")
    } else {
        format!("<p><a href=\"{attr}\">{name}</a></p>")
    }
}

/// `path` as a relative address that reads back as `path`.
fn address_of(path: &str) -> String {
    let mut address = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            '%' => address.push_str("%25"),
            '#' => address.push_str("%23"),
            '?' => address.push_str("%3F"),
            ' ' => address.push_str("%20"),
            c => address.push(c),
        }
    }
    address
}

fn link_or_topic_markdown(read: &LinkOrTopic, write: &dyn Fn(&str) -> String) -> String {
    let mut parts = Vec::new();
    if let Some(url) = read.url.as_deref() {
        let label = if read.title.is_empty() {
            url
        } else {
            read.title.as_str()
        };
        parts.push(write(&format!(
            "<p><a href=\"{}\">{}</a></p>",
            escape_html(url),
            escape_html(label)
        )));
    }
    if !read.text_html.trim().is_empty() {
        parts.push(write(&read.text_html));
    }
    parts.extend(
        read.attachments
            .iter()
            .map(|href| write(&address_html(href, name_of(href)))),
    );
    parts.join("\n\n")
}

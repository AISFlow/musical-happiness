//! The Atlassian Document Format (what Jira Cloud's API gives a description and a
//! comment in) as Markdown: paragraphs, headings, lists and task lists, code blocks,
//! quotes, panels as callouts, expands as toggles, rules, tables, and text with its
//! strong, emphasis, code, strike and link marks; mentions, emoji, statuses, dates and
//! cards as their text. Media (files Jira keeps) is not fetched: it is left out.
//!
//! A text is kept as the JSON it came as until it is converted, one at a time, so that
//! the tree of a document is held only while it is written; Markdown that grows past
//! [`markdown_bound`] of that JSON is given up for the document's text alone.

use fvoci_model::BODY_MAX_BYTES;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

use super::Deadline;
use super::jira_markup::jira_to_markdown;
use super::text::{escape_markdown, markdown_bound, markdown_table, parse_day, plain_markdown};
use crate::error::{AppError, Reason};

/// How deep nodes nest before the rest is left out (the JSON is held to less already).
const MOST_DEPTH: usize = 48;

/// The most bytes of JSON of one description or comment: twice what a body holds
/// ([`BODY_MAX_BYTES`]), so that no tree read of one is larger than that allows.
const MOST_TEXT_BYTES: usize = 2 * BODY_MAX_BYTES;

/// A description or comment as Jira's API gives it: an ADF document (an object, as
/// version 3 gives it) or wiki markup (text, version 2); anything else is no text.
#[derive(Debug, Default, Deserialize)]
#[serde(transparent)]
pub(crate) struct RichText(Option<Box<RawValue>>);

impl RichText {
    /// The text as Markdown, its markup read until `deadline`.
    ///
    /// # Errors
    ///
    /// Returns 413 for a text of more than [`MOST_TEXT_BYTES`] of JSON.
    pub(crate) fn to_markdown(&self, deadline: Deadline) -> Result<String, AppError> {
        let Some(raw) = &self.0 else {
            return Ok(String::new());
        };
        let json = raw.get();
        if json.len() > MOST_TEXT_BYTES {
            return Err(AppError::too_large(
                format_args!(
                    "a description or comment is more than {MOST_TEXT_BYTES} bytes of JSON, \
                     more than a body holds"
                ),
                u64::try_from(MOST_TEXT_BYTES).unwrap_or(u64::MAX),
            )
            .with_reason(Reason::ArchiveTooLarge));
        }
        let unread = |error: serde_json::Error| {
            AppError::bad_request(format_args!(
                "a description or comment cannot be read: {error}"
            ))
        };
        Ok(match json.as_bytes().first() {
            Some(b'"') => jira_to_markdown(
                &serde_json::from_str::<String>(json).map_err(unread)?,
                deadline,
            ),
            Some(b'{') => {
                let document: Value = serde_json::from_str(json).map_err(unread)?;
                let markdown = adf_to_markdown(&document);
                if markdown.len() > markdown_bound(json.len()) {
                    adf_text(&document)
                } else {
                    markdown
                }
            }
            _ => String::new(),
        })
    }
}

/// An ADF document as Markdown.
fn adf_to_markdown(document: &Value) -> String {
    let mut blocks = Vec::new();
    children_blocks(document, 0, &mut blocks);
    blocks.join("\n\n")
}

/// The text of an ADF document's text nodes, in order, as plain text.
fn adf_text(document: &Value) -> String {
    let mut words = Vec::new();
    let mut stack = vec![document];
    while let Some(node) = stack.pop() {
        if let Some(text) = node.get("text").and_then(Value::as_str) {
            words.push(text);
        }
        stack.extend(content(node).iter().rev());
    }
    plain_markdown(&words.join(" "))
}

fn content(node: &Value) -> &[Value] {
    node.get("content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn attr<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node.get("attrs").and_then(|attrs| attrs.get(name))
}

fn attr_str<'a>(node: &'a Value, name: &str) -> &'a str {
    attr(node, name).and_then(Value::as_str).unwrap_or("")
}

fn children_blocks(node: &Value, depth: usize, out: &mut Vec<String>) {
    if depth >= MOST_DEPTH {
        return;
    }
    for child in content(node) {
        if let Some(block) = block(child, depth + 1) {
            out.push(block);
        }
    }
}

/// The Markdown of a block node; `None` for one that shows nothing.
fn block(node: &Value, depth: usize) -> Option<String> {
    let kind = node.get("type").and_then(Value::as_str).unwrap_or("");
    let written = match kind {
        "paragraph" => inlines(node),
        "heading" => {
            let level = attr(node, "level")
                .and_then(Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 6);
            let level = usize::try_from(level).unwrap_or(1);
            format!("{} {}", "#".repeat(level), inlines(node))
        }
        "bulletList" | "orderedList" | "taskList" | "decisionList" => list(node, kind, depth),
        "codeBlock" => code_block(node),
        "blockquote" => quoted(&nested(node, depth), None),
        "panel" => {
            let alert = match attr_str(node, "panelType") {
                "warning" => "WARNING",
                "error" => "CAUTION",
                "success" => "TIP",
                _ => "NOTE",
            };
            quoted(&nested(node, depth), Some(alert))
        }
        "expand" | "nestedExpand" => {
            let title = escape_markdown(attr_str(node, "title"));
            let title = if title.is_empty() {
                "…".to_owned()
            } else {
                title
            };
            format!(
                "<details>\n<summary>{title}</summary>\n\n{}\n\n</details>",
                nested(node, depth)
            )
        }
        "rule" => "---".to_owned(),
        "table" => table(node),
        "blockCard" | "embedCard" => card(node),
        "mediaSingle" | "mediaGroup" | "media" | "extension" | "bodiedExtension" => String::new(),
        _ => nested(node, depth),
    };
    (!written.trim().is_empty()).then_some(written)
}

fn nested(node: &Value, depth: usize) -> String {
    let mut blocks = Vec::new();
    children_blocks(node, depth, &mut blocks);
    blocks.join("\n\n")
}

fn quoted(text: &str, alert: Option<&str>) -> String {
    let mut lines: Vec<String> = alert
        .map(|alert| format!("> [!{alert}]"))
        .into_iter()
        .collect();
    lines.extend(
        text.lines()
            .map(|line| format!("> {line}").trim_end().to_owned()),
    );
    lines.join("\n")
}

fn list(node: &Value, kind: &str, depth: usize) -> String {
    let mut items = Vec::new();
    for item in content(node) {
        let item_kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        let marker = match (kind, item_kind) {
            ("orderedList", _) => "1.".to_owned(),
            (_, "taskItem") if attr_str(item, "state") == "DONE" => "- [x]".to_owned(),
            (_, "taskItem") => "- [ ]".to_owned(),
            _ => "-".to_owned(),
        };
        // Task and decision items hold text; list items hold blocks.
        let body = if matches!(item_kind, "taskItem" | "decisionItem") {
            inlines(item)
        } else {
            nested(item, depth)
        };
        let mut lines = body.lines();
        let first = lines.next().unwrap_or("");
        let mut written = format!("{marker} {first}");
        for line in lines {
            written.push('\n');
            if !line.is_empty() {
                written.push_str("    ");
                written.push_str(line);
            }
        }
        items.push(written);
    }
    items.join("\n")
}

fn code_block(node: &Value) -> String {
    let code: String = content(node)
        .iter()
        .filter_map(|text| text.get("text").and_then(Value::as_str))
        .collect();
    let language = attr_str(node, "language");
    let language = if language
        .chars()
        .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '+' | '#' | '_'))
        && language.len() <= 32
    {
        language
    } else {
        ""
    };
    let mut longest = 0;
    let mut run = 0;
    for letter in code.chars() {
        run = if letter == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat(longest.max(2) + 1);
    format!(
        "{fence}{language}\n{}\n{fence}",
        code.trim_end_matches('\n')
    )
}

fn table(node: &Value) -> String {
    let rows: Vec<Vec<String>> = content(node)
        .iter()
        .map(|row| {
            content(row)
                .iter()
                .map(|cell| {
                    let mut blocks = Vec::new();
                    children_blocks(cell, 1, &mut blocks);
                    blocks.join(" ").replace('\n', " ").replace('|', "\\|")
                })
                .collect()
        })
        .collect();
    markdown_table(rows)
}

fn card(node: &Value) -> String {
    let url = attr_str(node, "url");
    if url.starts_with("https://") || url.starts_with("http://") {
        format!("<{}>", url.replace(['<', '>', ' '], ""))
    } else {
        String::new()
    }
}

/// The inline content of `node` as one Markdown line (hard breaks within).
fn inlines(node: &Value) -> String {
    let mut out = String::new();
    for child in content(node) {
        let kind = child.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => out.push_str(&marked_text(child)),
            "hardBreak" => out.push_str("\\\n"),
            "mention" => {
                let name = attr_str(child, "text");
                out.push_str(&escape_markdown(&format!(
                    "@{}",
                    name.trim_start_matches('@')
                )));
            }
            "emoji" => {
                let text = attr_str(child, "text");
                let shown = if text.is_empty() {
                    attr_str(child, "shortName")
                } else {
                    text
                };
                out.push_str(&escape_markdown(shown));
            }
            "status" => out.push_str(&escape_markdown(attr_str(child, "text"))),
            "date" => {
                let day = attr_str(child, "timestamp")
                    .parse::<i64>()
                    .ok()
                    .and_then(|millis| jiff::Timestamp::from_millisecond(millis).ok())
                    .and_then(|at| parse_day(&at.to_string()));
                out.push_str(&day.unwrap_or_default());
            }
            "inlineCard" => out.push_str(&card(child)),
            _ => out.push_str(&inlines(child)),
        }
    }
    out
}

/// A text node with its marks.
fn marked_text(node: &Value) -> String {
    let text = node.get("text").and_then(Value::as_str).unwrap_or("");
    if text.is_empty() {
        return String::new();
    }
    let marks = node
        .get("marks")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let has = |name: &str| {
        marks
            .iter()
            .any(|mark| mark.get("type").and_then(Value::as_str) == Some(name))
    };
    if has("code") {
        let ticks = "`".repeat(text.matches('`').count().min(8) + 1);
        return format!("{ticks} {text} {ticks}");
    }
    let mut written = escape_markdown(text);
    for (mark, wrap) in [("strike", "~~"), ("em", "*"), ("strong", "**")] {
        if has(mark) {
            written = format!("{wrap}{written}{wrap}");
        }
    }
    let href = marks
        .iter()
        .find(|mark| mark.get("type").and_then(Value::as_str) == Some("link"))
        .map(|mark| attr_str(mark, "href"));
    match href {
        Some(href)
            if href.starts_with("https://")
                || href.starts_with("http://")
                || href.starts_with("mailto:") =>
        {
            format!("[{written}](<{}>)", href.replace(['<', '>', ' '], ""))
        }
        _ => written,
    }
}

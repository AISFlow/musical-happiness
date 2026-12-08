//! Confluence's macros, as storage format writes them (`<ac:structured-macro>`, its
//! links, images and tasks) and as the HTML export draws them (`div`s of known
//! classes): info, note, warning and tip panels and the panel macro become callouts,
//! code and noformat a fenced code block, expand a toggle, status its text. Any other
//! macro shows the text of its body where it has one, and is otherwise left out with a
//! notice.

use std::fmt::Write as _;

use crate::app::import::summary::ImportWarningCode;
use crate::app::import::trackers::text::escape_markdown;
use crate::app::reader::dom::Page;

use super::emit::{MAX_NESTING, Writer, code_block, external, quote};

/// The callout each panel macro becomes (as the alerts of GitHub's Markdown name them).
fn alert_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "info" | "information" | "panel" | "adf-panel-info" => "NOTE",
        "note" | "adf-panel-note" => "WARNING",
        "warning" | "error" | "adf-panel-error" | "adf-panel-warning" => "CAUTION",
        "tip" | "success" | "adf-panel-success" => "TIP",
        _ => return None,
    })
}

/// Macros that show nothing of their own in a page that was exported.
const SILENT: [&str; 7] = [
    "anchor",
    "toc",
    "toc-zone",
    "children",
    "pagetree",
    "recently-updated",
    "contributors",
];

/// Whether the storage macro at `index` runs on in a line.
pub(crate) fn is_inline_macro(writer: &Writer<'_>, index: usize) -> bool {
    matches!(macro_name(writer.page, index), "status" | "anchor" | "jira")
}

fn macro_name(page: &Page, index: usize) -> &str {
    page.attr(index, "ac:name").unwrap_or("")
}

/// Whether the element at `index` has the class `class`.
pub(crate) fn has_class(page: &Page, index: usize, class: &str) -> bool {
    page.attr(index, "class")
        .is_some_and(|classes| classes.split_whitespace().any(|found| found == class))
}

/// The first child of `index` named `tag`.
fn child(writer: &Writer<'_>, index: usize, tag: &str) -> Option<usize> {
    writer
        .children(index)
        .into_iter()
        .find(|&at| writer.tag(at) == tag)
}

/// The value of the parameter `name` of the storage macro at `index`.
fn parameter(writer: &Writer<'_>, index: usize, name: &str) -> Option<String> {
    writer
        .children(index)
        .into_iter()
        .find(|&at| {
            writer.tag(at) == "ac:parameter" && writer.page.attr(at, "ac:name") == Some(name)
        })
        .map(|at| writer.page.text(at).trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// The blocks of a storage macro at `index`.
pub(crate) fn storage_macro(writer: &mut Writer<'_>, index: usize) -> Vec<String> {
    let name = macro_name(writer.page, index).to_ascii_lowercase();
    let body = child(writer, index, "ac:rich-text-body");
    if let Some(alert) = alert_of(&name) {
        let title = parameter(writer, index, "title");
        return callout(writer, body, title.as_deref(), alert);
    }
    match name.as_str() {
        "code" | "noformat" | "sql" => {
            let language = parameter(writer, index, "language").unwrap_or_default();
            child(writer, index, "ac:plain-text-body")
                .and_then(|text| code_block(&writer.page.text(text), &language))
                .into_iter()
                .collect()
        }
        "expand" => {
            let title = parameter(writer, index, "title");
            toggle(writer, body, title.as_deref())
        }
        _ if SILENT.contains(&name.as_str()) => Vec::new(),
        _ => {
            if let Some(body) = body {
                writer.blocks(body)
            } else {
                writer.note(
                    ImportWarningCode::MarkdownDegraded,
                    format!("the macro `{name}` is not imported"),
                );
                Vec::new()
            }
        }
    }
}

/// An inline storage macro at `index` into `line`.
pub(crate) fn inline_macro(writer: &mut Writer<'_>, index: usize, line: &mut String) {
    let name = macro_name(writer.page, index).to_ascii_lowercase();
    let shown = match name.as_str() {
        "status" => parameter(writer, index, "title"),
        "jira" => parameter(writer, index, "key"),
        _ => None,
    };
    if let Some(shown) = shown {
        line.push_str(&escape_markdown(&shown));
    }
}

/// A callout of `alert` with the blocks of `body`, its title first in bold.
fn callout(
    writer: &mut Writer<'_>,
    body: Option<usize>,
    title: Option<&str>,
    alert: &str,
) -> Vec<String> {
    let mut blocks: Vec<String> = title
        .filter(|title| !title.trim().is_empty())
        .map(|title| format!("**{}**", escape_markdown(title.trim())))
        .into_iter()
        .collect();
    if let Some(body) = body {
        blocks.extend(writer.nested(body));
    }
    if writer.nesting >= MAX_NESTING {
        return blocks;
    }
    quote(&blocks, Some(alert)).into_iter().collect()
}

/// A toggle titled `title` holding the blocks of `body`.
fn toggle(writer: &mut Writer<'_>, body: Option<usize>, title: Option<&str>) -> Vec<String> {
    let blocks = body.map_or_default(|body| writer.nested(body));
    if writer.nesting >= MAX_NESTING {
        return blocks;
    }
    let title = escape_markdown(title.map_or("", str::trim));
    let title = if title.is_empty() {
        "…".to_owned()
    } else {
        title
    };
    vec![format!(
        "<details>\n<summary>{title}</summary>\n\n{}\n\n</details>",
        blocks.join("\n\n")
    )]
}

/// A task of a storage task list: its marker and blocks.
pub(crate) fn storage_task(writer: &mut Writer<'_>, index: usize) -> (&'static str, Vec<String>) {
    let done = child(writer, index, "ac:task-status").is_some_and(|status| {
        writer
            .page
            .text(status)
            .trim()
            .eq_ignore_ascii_case("complete")
    });
    let body = child(writer, index, "ac:task-body").map_or_default(|body| writer.nested(body));
    (if done { "- [x]" } else { "- [ ]" }, body)
}

/// The language of the code block `<pre>` at `index` of the HTML export.
pub(crate) fn pre_language(writer: &Writer<'_>, index: usize) -> String {
    let params = writer
        .page
        .attr(index, "data-syntaxhighlighter-params")
        .unwrap_or("");
    params
        .split(';')
        .filter_map(|pair| pair.split_once(':'))
        .find(|(key, _)| key.trim() == "brush")
        .map_or_default(|(_, value)| value.trim().to_owned())
}

/// The blocks of an element of the HTML export that draws a macro, `None` for any
/// other element.
pub(crate) fn html_macro(writer: &mut Writer<'_>, index: usize) -> Option<Vec<String>> {
    let page = writer.page;
    if writer.tag(index) == "ac:adf-extension" {
        return Some(adf_extension(writer, index));
    }
    if writer.tag(index) != "div" {
        return None;
    }
    let classes: Vec<&str> = page
        .attr(index, "class")
        .unwrap_or("")
        .split_whitespace()
        .collect();
    if let Some(kind) = classes
        .iter()
        .find_map(|class| class.strip_prefix("confluence-information-macro-"))
        .filter(|kind| !matches!(*kind, "body" | "icon" | "has-icon"))
    {
        let alert = alert_of(kind).unwrap_or("NOTE");
        let title = descendant_with_class(page, index, "title").map(|at| page.text(at));
        let body = descendant_with_class(page, index, "confluence-information-macro-body");
        return Some(callout(writer, body, title.as_deref(), alert));
    }
    if classes.contains(&"expand-container") {
        let title =
            descendant_with_class(page, index, "expand-control-text").map(|at| page.text(at));
        let body = descendant_with_class(page, index, "expand-content");
        return Some(toggle(writer, body, title.as_deref()));
    }
    if classes.contains(&"code") && classes.contains(&"panel") {
        let pre = page
            .descendants(index)
            .into_iter()
            .find(|&at| page.tag(at) == "pre")?;
        return Some(
            code_block(&page.text(pre), &pre_language(writer, pre))
                .into_iter()
                .collect(),
        );
    }
    if classes.contains(&"panel") {
        let title = descendant_with_class(page, index, "panelHeader").map(|at| page.text(at));
        let body = descendant_with_class(page, index, "panelContent");
        return Some(callout(writer, body, title.as_deref(), "NOTE"));
    }
    None
}

/// A panel of Confluence Cloud's editor (`<ac:adf-extension>`): a callout of its
/// content, or its fallback for anything else.
fn adf_extension(writer: &mut Writer<'_>, index: usize) -> Vec<String> {
    let page = writer.page;
    let node = child(writer, index, "ac:adf-node");
    let panel = node.filter(|&node| page.attr(node, "type") == Some("panel"));
    if let Some(node) = panel {
        let kind = writer
            .children(node)
            .into_iter()
            .find(|&at| {
                page.tag(at) == "ac:adf-attribute" && page.attr(at, "key") == Some("panel-type")
            })
            .map_or_default(|at| page.text(at).trim().to_ascii_lowercase());
        let alert = alert_of(&format!("adf-panel-{kind}")).unwrap_or("NOTE");
        let body = child(writer, node, "ac:adf-content");
        return callout(writer, body, None, alert);
    }
    child(writer, index, "ac:adf-fallback").map_or_default(|fallback| writer.blocks(fallback))
}

fn descendant_with_class(page: &Page, index: usize, class: &str) -> Option<usize> {
    page.descendants(index)
        .into_iter()
        .skip(1)
        .find(|&at| has_class(page, at, class))
}

/// A storage link (`<ac:link>`) at `index` into `line`: to a page of the export, an
/// attachment, a user, or else its label.
pub(crate) fn storage_link(writer: &mut Writer<'_>, index: usize, line: &mut String) {
    let page = writer.page;
    let label = child(writer, index, "ac:plain-text-link-body")
        .map(|body| escape_markdown(page.text(body).trim()))
        .or_else(|| child(writer, index, "ac:link-body").map(|body| writer.inline_of(body)))
        .filter(|label| !label.is_empty());
    let children = writer.children(index);
    let target = children
        .iter()
        .copied()
        .find(|&at| writer.tag(at).starts_with("ri:"));
    let Some(target) = target else {
        line.push_str(&label.unwrap_or_default());
        return;
    };
    match writer.tag(target) {
        "ri:page" | "ri:blog-post" => {
            let title = page
                .attr(target, "ri:content-title")
                .unwrap_or("")
                .to_owned();
            if let Some(id) = writer.targets.page_by_title(&title) {
                let _ = write!(line, "[[{id}]]");
            } else {
                writer.note(
                    ImportWarningCode::UnresolvedReference,
                    format!("a page it links to is not in the export: {title}"),
                );
                line.push_str(&label.unwrap_or_else(|| escape_markdown(&title)));
            }
        }
        "ri:attachment" => {
            let name = page.attr(target, "ri:filename").unwrap_or("").to_owned();
            let label = label.unwrap_or_else(|| escape_markdown(&name));
            match writer.targets.attachment_by_name(&name) {
                Some(found) => {
                    let _ = write!(line, "[{label}]({found})");
                }
                None => line.push_str(&label),
            }
        }
        "ri:url" => {
            let value = page.attr(target, "ri:value").unwrap_or("");
            match external(value) {
                Some(address) => {
                    let label = label.unwrap_or_else(|| escape_markdown(value));
                    let _ = write!(line, "[{label}](<{address}>)");
                }
                None => line.push_str(&label.unwrap_or_default()),
            }
        }
        "ri:user" => {
            let name = page
                .attr(target, "ri:username")
                .map_or_else(|| "user".to_owned(), str::to_owned);
            line.push_str(&label.unwrap_or_else(|| escape_markdown(&format!("@{name}"))));
        }
        _ => line.push_str(&label.unwrap_or_default()),
    }
}

/// A storage image (`<ac:image>`) at `index` into `line`: an attachment of the page or
/// an address on the web.
pub(crate) fn storage_image(writer: &mut Writer<'_>, index: usize, line: &mut String) {
    let page = writer.page;
    let alt = escape_markdown(page.attr(index, "ac:alt").unwrap_or(""));
    for target in writer.children(index) {
        match writer.tag(target) {
            "ri:attachment" => {
                let name = page.attr(target, "ri:filename").unwrap_or("").to_owned();
                match writer.targets.attachment_by_name(&name) {
                    Some(found) => {
                        let _ = write!(line, "![{alt}]({found})");
                    }
                    None => writer.note(
                        ImportWarningCode::MissingLocalAsset,
                        format!("an image it shows is not in the export: {name}"),
                    ),
                }
                return;
            }
            "ri:url" => {
                if let Some(address) = external(page.attr(target, "ri:value").unwrap_or("")) {
                    let _ = write!(line, "![{alt}](<{address}>)");
                }
                return;
            }
            _ => {}
        }
    }
}

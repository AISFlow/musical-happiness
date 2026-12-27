//! The marks Markdown writes in HTML: `<strong>` and `<b>`, `<em>` and `<i>`, `<del>` and
//! `<s>`.
//!
//! Markdown closes no `**` between a sign and a letter, and Korean writes a particle right
//! after the word in bold: `**중요!**는` is asterisks to every reader of it, and
//! `<strong>중요!</strong>는` is bold. A body written in Markdown, by the server
//! (`body_markdown/write/marks.rs`) and by the web's copy, writes such a mark as
//! `<strong>`, `<em>` or `<del>`.
//!
//! Those three in lower case are all the web reads back
//! (`apps/web/src/lib/editor/markdown-html-marks.ts`): what is pasted there was copied from
//! a body. A file imported here comes from anywhere, and people write `<b>`, `<i>`, `<s>`
//! and capitals too: this reads those besides.
//!
//! Only a bare tag is a mark, its name in any case and nothing else in it, and only as
//! a pair around something in one run of inline text: a paragraph, a heading, a cell, the
//! line of a list's item, what a link shows, and in each what stands in one emphasis of
//! Markdown's. A tag with an attribute, one without its other, a pair around nothing and
//! every other tag stay the text they are, which no reader of a body takes for HTML. A run
//! is paired when it ends, so a mark never reaches past it.

use serde_json::{Value, json};

use super::super::markdown_nodes::{InlineItem, MARK_NAMES, collect_plain_text};
use super::super::summary::ImportWarningCode;
use super::{Converter, Frame, MARK_BOLD, MARK_ITALIC, MARK_STRIKE};
use crate::error::AppError;

/// The names of the tags that are marks, each with its slot of the marks.
const TAGS: [(&str, usize); 6] = [
    ("strong", MARK_BOLD),
    ("b", MARK_BOLD),
    ("em", MARK_ITALIC),
    ("i", MARK_ITALIC),
    ("del", MARK_STRIKE),
    ("s", MARK_STRIKE),
];

/// A tag named as a mark's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MarkTag {
    /// Which of [`TAGS`] it is.
    name: usize,
    closes: bool,
    /// Whether it is its name alone: no attribute, no space and no `/` at its end.
    bare: bool,
}

/// The tag of a mark that `html`, one whole tag as the parser cuts it, is; `None` for any
/// other tag, a comment and a declaration.
fn tag_of(html: &str) -> Option<MarkTag> {
    let inside = html.strip_prefix('<')?.strip_suffix('>')?;
    let (closes, inside) = match inside.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, inside),
    };
    let end = inside
        .find(|letter: char| letter.is_ascii_whitespace() || letter == '/')
        .unwrap_or(inside.len());
    let name = TAGS
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(&inside[..end]))?;
    Some(MarkTag {
        name,
        closes,
        bare: end == inside.len(),
    })
}

/// A tag of a mark where it stands in a run.
#[derive(Debug)]
struct Placed {
    tag: MarkTag,
    /// Which of the run's items holds its text.
    at: usize,
    /// How deep it stands: one, and one more for each emphasis of Markdown's around it.
    depth: usize,
    /// The least deep the run was since the tag before it: less than either stands, and the
    /// two are not in one emphasis.
    shallowest: usize,
}

/// A run of inline text as it is read: its items, and where the tags of marks are among
/// them, each as its text until the run is [finished](Self::finish).
#[derive(Debug)]
pub(super) struct InlineRun {
    items: Vec<InlineItem>,
    tags: Vec<Placed>,
    shallowest: usize,
}

impl Default for InlineRun {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            tags: Vec::new(),
            shallowest: usize::MAX,
        }
    }
}

/// What a run came to.
#[derive(Debug)]
struct Finished {
    items: Vec<InlineItem>,
    /// How many tags of marks stay text.
    unpaired: usize,
    /// How many times code stands between a pair, which has no other mark.
    code_unmarked: usize,
}

impl InlineRun {
    pub(super) const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(super) fn push(&mut self, item: InlineItem) {
        self.items.push(item);
    }

    pub(super) fn last_mut(&mut self) -> Option<&mut InlineItem> {
        self.items.last_mut()
    }

    /// Takes off the last item, which is no tag.
    pub(super) fn pop(&mut self) {
        self.items.pop();
    }

    /// Notes that the item pushed next is the text of `html`, if that is the tag of a mark,
    /// `depth` deep. Returns whether it is one: any other is text for good.
    fn expect_tag(&mut self, html: &str, depth: usize) -> bool {
        let Some(tag) = tag_of(html) else {
            return false;
        };
        self.tags.push(Placed {
            tag,
            at: self.items.len(),
            depth,
            shallowest: self.shallowest.min(depth),
        });
        self.shallowest = depth;
        true
    }

    /// Notes that an emphasis of Markdown's ended, and the run goes on `depth` deep.
    fn leave_emphasis(&mut self, depth: usize) {
        self.shallowest = self.shallowest.min(depth);
    }

    /// Ends every pair here: no tag before this has its other after it.
    pub(super) fn cut(&mut self) {
        self.leave_emphasis(0);
    }

    /// The items of the run, what stands between each pair of tags marked, and the tags of
    /// the pairs gone. In one pass, however many tags there are.
    fn finish(self) -> Finished {
        let mut unpaired = self.tags.len();
        if unpaired == 0 {
            return Finished {
                items: self.items,
                unpaired,
                code_unmarked: 0,
            };
        }
        let paired = pairs(&self.tags);
        let mut tags = self.tags.iter().zip(paired).peekable();
        let mut between = [0_usize; MARK_NAMES.len()];
        let mut code_unmarked = 0;
        let mut items = Vec::with_capacity(self.items.len());
        for (at, mut item) in self.items.into_iter().enumerate() {
            if let Some((placed, true)) = tags.next_if(|(placed, _)| placed.at == at) {
                unpaired -= 1;
                let count = &mut between[TAGS[placed.tag.name].1];
                *count = if placed.tag.closes {
                    count.saturating_sub(1)
                } else {
                    count.saturating_add(1)
                };
                continue;
            }
            if between.iter().any(|&count| count > 0) && !add_marks(&mut item, between) {
                code_unmarked += 1;
            }
            items.push(item);
        }
        Finished {
            items,
            unpaired,
            code_unmarked,
        }
    }
}

impl Converter<'_> {
    /// The run of inline text open here, if what is open holds one.
    pub(super) fn run(&mut self) -> Option<&mut InlineRun> {
        match self.frames.last_mut() {
            Some(
                Frame::Paragraph(run)
                | Frame::TableCell(run)
                | Frame::Heading { inlines: run, .. }
                | Frame::Link { inlines: run, .. }
                | Frame::ListItem {
                    pending_inlines: run,
                    ..
                },
            ) => Some(run),
            _ => None,
        }
    }

    /// How deep a tag stands here ([`Placed::depth`]).
    fn depth(&self) -> usize {
        self.mark_counts
            .iter()
            .fold(1, |depth, &count| depth.saturating_add(count))
    }

    pub(super) fn enter_emphasis(&mut self, mark: usize) {
        self.mark_counts[mark] = self.mark_counts[mark].saturating_add(1);
    }

    pub(super) fn leave_emphasis(&mut self, mark: usize) {
        self.mark_counts[mark] = self.mark_counts[mark].saturating_sub(1);
        let depth = self.depth();
        if let Some(run) = self.run() {
            run.leave_emphasis(depth);
        }
    }

    /// A tag in a line of text, as the text it is: the tag of a mark until its run ends, any
    /// other for good.
    pub(super) fn push_html(&mut self, html: &str) -> Result<(), AppError> {
        if html.is_empty() {
            return Ok(());
        }
        let depth = self.depth();
        if !self.run().is_some_and(|run| run.expect_tag(html, depth)) {
            self.note_html();
        }
        self.push_text(html)
    }

    fn note_html(&mut self) {
        self.note(
            ImportWarningCode::MarkdownDegraded,
            "HTML rendered as plain text",
        );
    }

    /// The items of a run that ended, the pairs of its tags read as marks.
    pub(super) fn finish_run(&mut self, run: InlineRun) -> Vec<InlineItem> {
        let finished = run.finish();
        for _ in 0..finished.unpaired {
            self.note_html();
        }
        for _ in 0..finished.code_unmarked {
            self.note(
                ImportWarningCode::MarkdownDegraded,
                "formatting marks combined with inline code dropped",
            );
        }
        finished.items
    }

    /// The text of a run that is written as text itself, its tags too.
    pub(super) fn finish_as_text(&mut self, run: &InlineRun) -> String {
        for _ in &run.tags {
            self.note_html();
        }
        collect_plain_text(&run.items)
    }
}

/// The tags open in one emphasis of Markdown's.
struct Level {
    depth: usize,
    open: Vec<usize>,
    /// How many of `open` are of each of [`TAGS`]: a closing tag looks for its other only
    /// where there is one, so that each tag is passed once.
    standing: [usize; TAGS.len()],
}

/// Whether each of `tags` is of a pair. A closing tag takes the nearest of its name still
/// open, bare or not, so that the end of a pair with an attribute closes no other; those
/// opened since have no other. It is a mark if both are bare and something is between.
fn pairs(tags: &[Placed]) -> Vec<bool> {
    let mut paired = vec![false; tags.len()];
    let mut levels: Vec<Level> = Vec::new();
    for (index, placed) in tags.iter().enumerate() {
        while levels
            .last()
            .is_some_and(|level| level.depth > placed.shallowest)
        {
            levels.pop();
        }
        if levels.last().is_none_or(|level| level.depth < placed.depth) {
            levels.push(Level {
                depth: placed.depth,
                open: Vec::new(),
                standing: [0; TAGS.len()],
            });
        }
        let Some(level) = levels.last_mut() else {
            continue;
        };
        let tag = placed.tag;
        if !tag.closes {
            level.open.push(index);
            level.standing[tag.name] += 1;
            continue;
        }
        while level.standing[tag.name] > 0 {
            let Some(last) = level.open.pop() else {
                break;
            };
            let opened = &tags[last];
            level.standing[opened.tag.name] -= 1;
            if opened.tag.name != tag.name {
                continue;
            }
            if opened.tag.bare && tag.bare && opened.at + 1 < placed.at {
                paired[last] = true;
                paired[index] = true;
            }
            break;
        }
    }
    paired
}

/// Gives a text the marks counted in `between` besides its own, in the order of
/// [`MARK_NAMES`] and before a link. Returns `false` for code, which has no other mark.
fn add_marks(item: &mut InlineItem, between: [usize; MARK_NAMES.len()]) -> bool {
    let InlineItem::Node(node) = item else {
        return true;
    };
    if node.0.get("type").and_then(Value::as_str) != Some("text") {
        return true;
    }
    let Some(object) = node.0.as_object_mut() else {
        return true;
    };
    let had = match object.get_mut("marks").map(Value::take) {
        Some(Value::Array(marks)) => marks,
        _ => Vec::new(),
    };
    let named = |mark: &Value, name: &str| mark.get("type").and_then(Value::as_str) == Some(name);
    if had.iter().any(|mark| named(mark, "code")) {
        object.insert("marks".to_owned(), Value::Array(had));
        return false;
    }
    let mut marks: Vec<Value> = MARK_NAMES
        .iter()
        .zip(between)
        .filter(|(name, count)| *count > 0 || had.iter().any(|mark| named(mark, name)))
        .map(|(name, _)| json!({"type": name}))
        .collect();
    marks.extend(
        had.into_iter()
            .filter(|mark| !MARK_NAMES.iter().any(|name| named(mark, name))),
    );
    object.insert("marks".to_owned(), Value::Array(marks));
    true
}

#[cfg(test)]
mod tests;

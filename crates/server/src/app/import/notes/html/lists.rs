//! The lists of a note's HTML as Markdown's: bulleted, numbered, and Evernote's lists of
//! tasks, nested as the items that hold them are, or as a list right inside a list is.

use super::super::html_parts::{
    Chunk, Line, flush, has_style, indent_after_first, item_pad, join, join_item,
};
use super::{Kind, MOST_LISTS, Writer};

/// How the items of a list are marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Marks {
    /// Evernote's checkboxes, each ticked as its item's `--en-checked` says.
    Tasks,
    /// Bullets.
    Bullets,
    /// Numbers, from this one (`<ol start>`, which may be 0).
    Numbers(u32),
}

impl Writer<'_, '_> {
    pub(super) fn list(&mut self, node: usize, chunks: &mut Vec<Chunk>) {
        let ordered = self.page.tag(node) == "ol";
        let todo = has_style(
            self.page.attr(node, "style").unwrap_or_default(),
            "en-todo:true",
        );
        let start = self
            .page
            .attr(node, "start")
            .and_then(|start| start.trim().parse::<u32>().ok())
            .unwrap_or(1);
        let items: Vec<usize> = self.page.item(node).children.clone();
        let marks = match (ordered, todo) {
            (_, true) => Marks::Tasks,
            (true, false) => Marks::Numbers(start),
            (false, false) => Marks::Bullets,
        };
        self.list_items(&items, marks, chunks);
    }

    /// The items of a list, marked as `marks` says.
    pub(super) fn list_items(&mut self, items: &[usize], marks: Marks, chunks: &mut Vec<Chunk>) {
        let flat = self.lists >= MOST_LISTS;
        self.lists += 1;
        let mut written = Vec::new();
        let mut number = if let Marks::Numbers(first) = marks {
            first
        } else {
            0
        };
        let mut pad = 0;
        for &item in items {
            if matches!(self.page.item(item).kind, Kind::Text(ref text) if text.trim().is_empty()) {
                continue;
            }
            if matches!(self.page.tag(item), "ul" | "ol") {
                if flat {
                    self.list(item, chunks);
                } else {
                    self.nested_list(item, pad, &mut written);
                }
                continue;
            }
            let inner = if self.page.tag(item) == "li" {
                self.blocks(item)
            } else {
                let mut text = Line::default();
                self.inline(item, &mut text);
                let mut lone = Vec::new();
                flush(&mut text, &mut lone);
                lone
            };
            if flat {
                chunks.extend(inner);
                continue;
            }
            let style = self.page.attr(item, "style").unwrap_or_default();
            let mark = match marks {
                Marks::Tasks if has_style(style, "en-checked:true") => "- [x] ".to_owned(),
                Marks::Tasks => "- [ ] ".to_owned(),
                // Bulleted otherwise than tasks, so that a list of tasks beside stays one.
                Marks::Bullets => "* ".to_owned(),
                Marks::Numbers(_) => {
                    let mark = format!("{number}. ");
                    number = number.saturating_add(1);
                    mark
                }
            };
            let item = indent_after_first(&mark, &join_item(&inner));
            if !self.spend(item.len()) {
                break;
            }
            pad = item_pad(&mark);
            written.push(item);
        }
        self.lists -= 1;
        if !written.is_empty() {
            chunks.push(Chunk {
                text: written.join("\n"),
                list: true,
            });
        }
    }

    /// A list right inside a list, not in an item of it (`ul > ul`, as the editors of
    /// Evernote and Apple Notes nest one): under the item before it, indented by `pad` as
    /// what that item holds is, or on its own where no item came before it.
    fn nested_list(&mut self, node: usize, pad: usize, written: &mut Vec<String>) {
        let mut nested = Vec::new();
        self.list(node, &mut nested);
        let text = join(&nested);
        let Some(last) = written.last_mut() else {
            if !text.is_empty() {
                written.push(text);
            }
            return;
        };
        let indented = indent_after_first(&" ".repeat(pad), &text);
        if !text.is_empty() && self.spend(indented.len()) {
            last.push('\n');
            last.push_str(&indented);
        }
    }
}

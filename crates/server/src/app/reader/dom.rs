//! The tree of a page as the reader keeps it: html5ever builds it as a browser would
//! ([`parse`], into the tree of [`tree`]), and the reader copies what it may show into a
//! flat [`Page`] of elements and text. What runs, embeds or asks (scripts, styles,
//! frames, objects, forms, `<svg>` and `<math>`) is not copied, nor any comment: no later
//! step can let it through, because it is not there. Every walk of the tree is a loop, not a
//! recursion. The parser is given the page a piece at a time, and no more once its tree
//! passes a bound (nodes, elements open, places moved: [`tree::Spent`]) or the time to
//! read it is up, so a page made to be deep, large or slow costs no more than that time.

mod tree;

use std::rc::Rc;
use std::time::{Duration, Instant};

use html5ever::tendril::{StrTendril, TendrilSink as _};
use html5ever::{ParseOpts, ns, parse_document};

pub(in crate::app) use tree::MOST_NODES;
use tree::{Data, Handle, Sink, Spent};

/// How much of a page the parser is given at a time: the bounds are looked at between.
const PIECE_BYTES: usize = 8 * 1024;
/// The longest a page is read: what is not read by then is left out. Some of what a page
/// may hold costs the parser the square of its size where no bound of the tree sees it
/// (a tag of ever more attributes); a page of ordinary size takes a few milliseconds.
const READING_TIME: Duration = Duration::from_secs(2);
/// The deepest an element of a [`Page`] is: one deeper is left out, its children kept
/// in its place.
const MOST_DEPTH: usize = 160;

/// The elements a [`Page`] never holds, with everything in them.
const LEFT_OUT: [&str; 25] = [
    "applet", "audio", "button", "canvas", "datalist", "dialog", "embed", "fieldset", "form",
    "frame", "frameset", "iframe", "input", "map", "noembed", "noframes", "noscript", "object",
    "option", "script", "select", "style", "template", "textarea", "video",
];

/// A page: its nodes, the document first (index 0).
#[derive(Debug, Default)]
pub(in crate::app) struct Page {
    nodes: Vec<Item>,
    /// Whether the reading stopped before the end of the HTML ([`parse_within`]).
    cut: bool,
}

/// One node of a [`Page`].
#[derive(Debug)]
pub(in crate::app) struct Item {
    /// Its parent; the document is its own.
    pub(in crate::app) parent: usize,
    pub(in crate::app) children: Vec<usize>,
    pub(in crate::app) kind: Kind,
}

/// What a node of a [`Page`] is.
#[derive(Debug)]
pub(in crate::app) enum Kind {
    /// The document.
    Document,
    /// An HTML element: its name in small letters, and its attributes.
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
    },
    /// Text.
    Text(String),
}

impl Page {
    /// Whether only the first part of the HTML was read: its time or its bounds ran out.
    pub(in crate::app) const fn is_cut(&self) -> bool {
        self.cut
    }

    /// How many nodes the page holds.
    pub(in crate::app) fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The node at `index`.
    pub(in crate::app) fn item(&self, index: usize) -> &Item {
        &self.nodes[index]
    }

    /// The name of the element at `index`, `""` for any other node.
    pub(in crate::app) fn tag(&self, index: usize) -> &str {
        match &self.nodes[index].kind {
            Kind::Element { tag, .. } => tag,
            Kind::Document | Kind::Text(_) => "",
        }
    }

    /// The value of the attribute `name` of the element at `index`.
    pub(in crate::app) fn attr(&self, index: usize, name: &str) -> Option<&str> {
        match &self.nodes[index].kind {
            Kind::Element { attrs, .. } => attrs
                .iter()
                .find(|(attr, _)| attr == name)
                .map(|(_, value)| value.as_str()),
            Kind::Document | Kind::Text(_) => None,
        }
    }

    /// The elements named `tag`, in the order of the document.
    pub(in crate::app) fn elements(&self, tag: &str) -> Vec<usize> {
        (0..self.nodes.len())
            .filter(|&index| self.tag(index) == tag)
            .collect()
    }

    /// The nodes under `index`, itself first, in the order of the document.
    pub(in crate::app) fn descendants(&self, index: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut stack = vec![index];
        while let Some(at) = stack.pop() {
            found.push(at);
            stack.extend(self.nodes[at].children.iter().rev());
        }
        found
    }

    /// The text under `index`, its spaces as they are.
    pub(in crate::app) fn text(&self, index: usize) -> String {
        self.text_bounded(index, usize::MAX)
    }

    /// Up to `limit` characters of the text under `index`, its spaces as they are.
    pub(in crate::app) fn text_bounded(&self, index: usize, limit: usize) -> String {
        let mut text = String::new();
        let mut count = 0;
        let mut stack = vec![index];
        while let Some(at) = stack.pop() {
            if count >= limit {
                break;
            }
            match &self.nodes[at].kind {
                Kind::Text(part) => {
                    for c in part.chars() {
                        if count >= limit {
                            break;
                        }
                        text.push(c);
                        count += 1;
                    }
                }
                Kind::Document | Kind::Element { .. } => {
                    stack.extend(self.nodes[at].children.iter().rev());
                }
            }
        }
        text
    }

    /// Takes every node marked in `removed` out of the page, with what is under it.
    pub(super) fn prune_all(&mut self, removed: &[bool]) {
        for (index, item) in self.nodes.iter_mut().enumerate() {
            if !removed[index] {
                item.children.retain(|&child| !removed[child]);
            }
        }
    }

    fn push(&mut self, parent: usize, kind: Kind) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Item {
            parent,
            children: Vec::new(),
            kind,
        });
        if index != parent {
            self.nodes[parent].children.push(index);
        }
        index
    }
}

/// The page of `html`, as a browser would build it, without what [`LEFT_OUT`] names:
/// of a page that passes a bound of [`Spent`] or [`READING_TIME`], what came before.
pub(in crate::app) fn parse(html: &str) -> Page {
    parse_within(html, READING_TIME)
}

/// When a reading that begins now ends: one [`READING_TIME`] on. The pages of a feed's
/// entries are read until one such time together, not each for a time of its own.
pub(super) fn reading_ends() -> Instant {
    Instant::now() + READING_TIME
}

/// [`parse`], reading until `ends` at the latest: nothing once it has passed.
pub(in crate::app) fn parse_until(html: &str, ends: Instant) -> Page {
    parse_within(html, ends.saturating_duration_since(Instant::now()))
}

/// [`parse`], reading for at most `time`.
pub(in crate::app) fn parse_within(html: &str, time: Duration) -> Page {
    read_within(html, time).page
}

/// A page as far as it was read, and what cut the reading short, if anything did.
#[derive(Debug)]
pub(in crate::app) struct Reading {
    pub(in crate::app) page: Page,
    pub(in crate::app) cut: Option<Cut>,
}

/// What cut the reading of a page short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app) enum Cut {
    /// The tree passed a bound of [`Spent`]: the page is larger or deeper than is read.
    Bound,
    /// The time to read it was up.
    Time,
}

/// [`parse_within`], telling whether all of the page was read: an import keeps a page
/// whole or refuses it, where the reader shows what came before.
pub(in crate::app) fn read_within(html: &str, time: Duration) -> Reading {
    let started = Instant::now();
    let spent = Rc::new(Spent::default());
    let mut parser = parse_document(Sink::new(Rc::clone(&spent)), ParseOpts::default());
    let mut rest = html;
    while !rest.is_empty() && !spent.over() && started.elapsed() < time {
        let (piece, after) = rest.split_at(rest.floor_char_boundary(PIECE_BYTES));
        parser.process(StrTendril::from_slice(piece));
        rest = after;
    }
    let cut = if spent.over() {
        Some(Cut::Bound)
    } else if !rest.is_empty() {
        Some(Cut::Time)
    } else {
        None
    };
    let mut page = copy(&parser.finish());
    page.cut = cut.is_some();
    Reading { page, cut }
}

/// Copies the parser's tree under `document` into a [`Page`].
fn copy(document: &Handle) -> Page {
    let mut page = Page::default();
    page.push(0, Kind::Document);
    // (node, the index of its parent in the page, how deep that parent is)
    let mut stack: Vec<(Handle, usize, usize)> = document
        .children
        .borrow()
        .iter()
        .rev()
        .map(|child| (Rc::clone(child), 0, 0))
        .collect();
    while let Some((handle, parent, depth)) = stack.pop() {
        let at = match &handle.data {
            Data::Text(text) => {
                page.push(parent, Kind::Text(text.borrow().to_string()));
                continue;
            }
            Data::Document | Data::Other => continue,
            Data::Element { name, attrs, .. } => {
                let tag = name.local.to_ascii_lowercase().to_string();
                if name.ns != ns!(html) || LEFT_OUT.contains(&tag.as_str()) {
                    continue;
                }
                if depth >= MOST_DEPTH {
                    (parent, depth)
                } else {
                    let attrs = attrs
                        .borrow()
                        .iter()
                        .map(|attr| {
                            let name = attr.name.local.to_ascii_lowercase().to_string();
                            (name, attr.value.to_string())
                        })
                        .collect();
                    (page.push(parent, Kind::Element { tag, attrs }), depth + 1)
                }
            }
        };
        let children = handle.children.borrow();
        stack.extend(
            children
                .iter()
                .rev()
                .map(|child| (Rc::clone(child), at.0, at.1)),
        );
    }
    page
}

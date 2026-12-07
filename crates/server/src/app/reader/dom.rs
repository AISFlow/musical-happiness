//! The tree of a page as the reader keeps it: html5ever builds it as a browser would
//! ([`parse`]), and the reader copies what it may show into a flat [`Page`] of elements
//! and text. What runs, embeds or asks (scripts, styles, frames, objects, forms, SVG and
//! MathML) is not copied, nor any comment: no later step can let it through, because it
//! is not there. Every walk of the tree is a loop, not a recursion, and the tree has
//! bounds (nodes, depth), so a page made to be deep or large costs no more than its
//! bytes.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink as _};
use html5ever::{Attribute, ParseOpts, QualName, ns, parse_document};

/// The most nodes the parser's tree keeps: what comes after is not put in it.
const MOST_NODES: usize = 200_000;
/// The deepest an element of a [`Page`] is: one deeper is left out, its children kept
/// in its place.
const MOST_DEPTH: usize = 160;

/// The elements a [`Page`] never holds, with everything in them.
const LEFT_OUT: [&str; 25] = [
    "applet", "audio", "button", "canvas", "datalist", "dialog", "embed", "fieldset",
    "form", "frame", "frameset", "iframe", "input", "map", "noembed", "noframes",
    "noscript", "object", "option", "script", "select", "style", "template", "textarea",
    "video",
];

/// A page: its nodes, the document first (index 0).
#[derive(Debug, Default)]
pub(super) struct Page {
    nodes: Vec<Item>,
}

/// One node of a [`Page`].
#[derive(Debug)]
pub(super) struct Item {
    /// Its parent; the document is its own.
    pub(super) parent: usize,
    pub(super) children: Vec<usize>,
    pub(super) kind: Kind,
}

/// What a node of a [`Page`] is.
#[derive(Debug)]
pub(super) enum Kind {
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
    /// The node at `index`.
    pub(super) fn item(&self, index: usize) -> &Item {
        &self.nodes[index]
    }

    /// The name of the element at `index`, `""` for any other node.
    pub(super) fn tag(&self, index: usize) -> &str {
        match &self.nodes[index].kind {
            Kind::Element { tag, .. } => tag,
            Kind::Document | Kind::Text(_) => "",
        }
    }

    /// The value of the attribute `name` of the element at `index`.
    pub(super) fn attr(&self, index: usize, name: &str) -> Option<&str> {
        match &self.nodes[index].kind {
            Kind::Element { attrs, .. } => attrs
                .iter()
                .find(|(attr, _)| attr == name)
                .map(|(_, value)| value.as_str()),
            Kind::Document | Kind::Text(_) => None,
        }
    }

    /// The elements named `tag`, in the order of the document.
    pub(super) fn elements(&self, tag: &str) -> Vec<usize> {
        (0..self.nodes.len())
            .filter(|&index| self.tag(index) == tag)
            .collect()
    }

    /// The nodes under `index`, itself first, in the order of the document.
    pub(super) fn descendants(&self, index: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut stack = vec![index];
        while let Some(at) = stack.pop() {
            found.push(at);
            stack.extend(self.nodes[at].children.iter().rev());
        }
        found
    }

    /// The text under `index`, its spaces as they are.
    pub(super) fn text(&self, index: usize) -> String {
        let mut text = String::new();
        for at in self.descendants(index) {
            if let Kind::Text(part) = &self.nodes[at].kind {
                text.push_str(part);
            }
        }
        text
    }

    /// Takes the node at `index` out of the page, with what is under it.
    pub(super) fn prune(&mut self, index: usize) {
        let parent = self.nodes[index].parent;
        if parent != index {
            self.nodes[parent].children.retain(|&child| child != index);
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

/// The page of `html`, as a browser would build it, without what [`LEFT_OUT`] names.
pub(super) fn parse(html: &str) -> Page {
    let sink = Sink {
        document: node(Data::Document),
        nodes: Cell::new(0),
    };
    let document = parse_document(sink, ParseOpts::default()).one(StrTendril::from_slice(html));
    copy(&document)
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
        stack.extend(children.iter().rev().map(|child| (Rc::clone(child), at.0, at.1)));
    }
    page
}

type Handle = Rc<Node>;

/// A node of the parser's tree.
struct Node {
    data: Data,
    parent: Cell<Option<Weak<Node>>>,
    children: RefCell<Vec<Handle>>,
}

enum Data {
    Document,
    Element {
        name: QualName,
        attrs: RefCell<Vec<Attribute>>,
        template: Option<Handle>,
    },
    Text(RefCell<StrTendril>),
    /// A comment, a processing instruction: kept by nobody.
    Other,
}

fn node(data: Data) -> Handle {
    Rc::new(Node {
        data,
        parent: Cell::new(None),
        children: RefCell::new(Vec::new()),
    })
}

/// A tree is dropped in a loop: dropped by recursion, a deep one would overflow the stack.
impl Drop for Node {
    fn drop(&mut self) {
        let mut nodes = std::mem::take(self.children.get_mut());
        if let Data::Element {
            template: Some(template),
            ..
        } = &self.data
        {
            nodes.push(Rc::clone(template));
        }
        while let Some(node) = nodes.pop() {
            // Only what nobody else holds goes now: its children go after it, here.
            if Rc::strong_count(&node) == 1 {
                nodes.append(&mut node.children.borrow_mut());
            }
        }
    }
}

/// What builds the parser's tree, keeping at most [`MOST_NODES`] nodes in it.
struct Sink {
    document: Handle,
    nodes: Cell<usize>,
}

impl Sink {
    /// Counts a node to be put in the tree; `false` past [`MOST_NODES`].
    fn room(&self) -> bool {
        let nodes = self.nodes.get();
        self.nodes.set(nodes.saturating_add(1));
        nodes < MOST_NODES
    }

    /// Puts `child` among the children of `parent`: before `sibling`, or last. Text
    /// next to text joins it.
    fn put(&self, parent: &Handle, child: NodeOrText<Handle>, sibling: Option<&Handle>) {
        let child = match child {
            NodeOrText::AppendText(text) => {
                let children = parent.children.borrow();
                let index = position(&children, sibling);
                if let Some(previous) = index.checked_sub(1).and_then(|i| children.get(i))
                    && let Data::Text(previous) = &previous.data
                {
                    previous.borrow_mut().push_tendril(&text);
                    return;
                }
                node(Data::Text(RefCell::new(text)))
            }
            NodeOrText::AppendNode(node) => node,
        };
        if !self.room() {
            return;
        }
        detach(&child);
        child.parent.set(Some(Rc::downgrade(parent)));
        let mut children = parent.children.borrow_mut();
        let index = position(&children, sibling);
        children.insert(index, child);
    }
}

/// Where `sibling` is among `children`; past the last if it is none of them.
fn position(children: &[Handle], sibling: Option<&Handle>) -> usize {
    sibling
        .and_then(|sibling| children.iter().position(|child| Rc::ptr_eq(child, sibling)))
        .unwrap_or(children.len())
}

/// The parent of `target`, if it has one.
fn parent_of(target: &Handle) -> Option<Handle> {
    let weak = target.parent.take()?;
    let parent = weak.upgrade();
    target.parent.set(Some(weak));
    parent
}

/// Takes `target` out of its parent's children.
fn detach(target: &Handle) {
    let Some(parent) = target.parent.take().and_then(|parent| parent.upgrade()) else {
        return;
    };
    parent
        .children
        .borrow_mut()
        .retain(|child| !Rc::ptr_eq(child, target));
}

impl TreeSink for Sink {
    type Handle = Handle;
    type Output = Handle;
    type ElemName<'a> = &'a QualName;

    fn finish(self) -> Handle {
        self.document
    }

    fn parse_error(&self, _message: Cow<'static, str>) {}

    fn get_document(&self) -> Handle {
        Rc::clone(&self.document)
    }

    fn elem_name<'a>(&'a self, target: &'a Handle) -> &'a QualName {
        match &target.data {
            Data::Element { name, .. } => name,
            Data::Document | Data::Text(_) | Data::Other => {
                unreachable!("the parser names elements alone")
            }
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, flags: ElementFlags) -> Handle {
        node(Data::Element {
            name,
            attrs: RefCell::new(attrs),
            template: flags.template.then(|| node(Data::Document)),
        })
    }

    fn create_comment(&self, _text: StrTendril) -> Handle {
        node(Data::Other)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Handle {
        node(Data::Other)
    }

    fn append(&self, parent: &Handle, child: NodeOrText<Handle>) {
        self.put(parent, child, None);
    }

    fn append_based_on_parent_node(
        &self,
        element: &Handle,
        prev_element: &Handle,
        child: NodeOrText<Handle>,
    ) {
        if parent_of(element).is_some() {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _name: StrTendril, _public: StrTendril, _system: StrTendril) {}

    fn get_template_contents(&self, target: &Handle) -> Handle {
        match &target.data {
            Data::Element {
                template: Some(template),
                ..
            } => Rc::clone(template),
            _ => node(Data::Document),
        }
    }

    fn same_node(&self, x: &Handle, y: &Handle) -> bool {
        Rc::ptr_eq(x, y)
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Handle, new_node: NodeOrText<Handle>) {
        if let Some(parent) = parent_of(sibling) {
            self.put(&parent, new_node, Some(sibling));
        }
    }

    fn add_attrs_if_missing(&self, target: &Handle, attrs: Vec<Attribute>) {
        if let Data::Element { attrs: kept, .. } = &target.data {
            let mut kept = kept.borrow_mut();
            for attr in attrs {
                if !kept.iter().any(|old| old.name == attr.name) {
                    kept.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        detach(target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let moved = std::mem::take(&mut *node.children.borrow_mut());
        for child in &moved {
            child.parent.set(Some(Rc::downgrade(new_parent)));
        }
        new_parent.children.borrow_mut().extend(moved);
    }
}

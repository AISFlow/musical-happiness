//! The tree html5ever builds a page into ([`Sink`]), and what building it costs
//! ([`Spent`]): [`super::parse`] gives the parser no more of a page once a bound is
//! passed. A tree is dropped in a loop, so a deep one cannot overflow the stack.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use html5ever::interface::{ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::StrTendril;
use html5ever::{Attribute, QualName};

/// The most nodes the parser's tree keeps: what comes after is not put in it, and the
/// rest of the page is not read.
pub(in crate::app) const MOST_NODES: usize = 200_000;
/// The most elements open one in another before the rest of the page is not read: at
/// many a tag html5ever looks through every element open, so a page nested ever deeper
/// would cost the square of its tags.
const MOST_OPEN: usize = 512;
/// The most places among the children of elements the tree may look through or move,
/// all told, to put a node before a sibling or to move one (a table's foster parenting,
/// misnested tags), before the rest of the page is not read: each costs as many places
/// as the element has children, so many of them would cost the square of the nodes.
const MOST_SHIFTED: usize = 8_000_000;
/// What building the parser's tree has cost so far, which [`super::parse`] reads between the
/// pieces of a page it gives the parser.
#[derive(Debug, Default)]
pub(super) struct Spent {
    /// The nodes counted to be put in the tree.
    nodes: Cell<usize>,
    /// How deep the deepest node put in the tree is: as deep as the elements open.
    deepest: Cell<usize>,
    /// The places among children looked through or moved.
    shifted: Cell<usize>,
}

impl Spent {
    /// Whether a bound is passed, and the rest of the page is not to be read.
    pub(super) fn over(&self) -> bool {
        self.nodes.get() >= MOST_NODES
            || self.deepest.get() >= MOST_OPEN
            || self.shifted.get() >= MOST_SHIFTED
    }

    fn shift(&self, places: usize) {
        self.shifted.set(self.shifted.get().saturating_add(places));
    }
}

pub(super) type Handle = Rc<Node>;

/// A node of the parser's tree.
pub(super) struct Node {
    pub(super) data: Data,
    parent: Cell<Option<Weak<Node>>>,
    pub(super) children: RefCell<Vec<Handle>>,
    /// How deep it was put: one deeper than its parent then.
    depth: Cell<usize>,
}

/// What a node of the parser's tree is.
pub(super) enum Data {
    Document,
    Element {
        name: QualName,
        attrs: RefCell<Vec<Attribute>>,
        template: RefCell<Option<Handle>>,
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
        depth: Cell::new(0),
    })
}

/// A tree is dropped in a loop: dropped by recursion, a deep one would overflow the stack.
impl Drop for Node {
    fn drop(&mut self) {
        let mut nodes = std::mem::take(self.children.get_mut());
        if let Data::Element { template, .. } = &mut self.data
            && let Some(template) = template.get_mut().take()
        {
            nodes.push(template);
        }
        while let Some(node) = nodes.pop() {
            // Only what nobody else holds goes now: its children and template go after it, here.
            if Rc::strong_count(&node) == 1 {
                nodes.append(&mut node.children.borrow_mut());
                if let Data::Element { template, .. } = &node.data
                    && let Some(template) = template.borrow_mut().take()
                {
                    nodes.push(template);
                }
            }
        }
    }
}

/// What builds the parser's tree, keeping at most [`MOST_NODES`] nodes in it and
/// counting what it costs in [`Spent`].
pub(super) struct Sink {
    document: Handle,
    spent: Rc<Spent>,
}

impl Sink {
    /// A sink for one page, counting what it costs in `spent`.
    pub(super) fn new(spent: Rc<Spent>) -> Self {
        Self {
            document: node(Data::Document),
            spent,
        }
    }

    /// Counts a node to be put in the tree; `false` past [`MOST_NODES`].
    fn room(&self) -> bool {
        let nodes = self.spent.nodes.get();
        self.spent.nodes.set(nodes.saturating_add(1));
        nodes < MOST_NODES
    }

    /// Where `sibling` is among `children`, past the last if it is none of them; looking
    /// for it, and putting a node there, costs as many places as there are children.
    fn position(&self, children: &[Handle], sibling: Option<&Handle>) -> usize {
        let Some(sibling) = sibling else {
            return children.len();
        };
        self.spent.shift(children.len());
        children
            .iter()
            .position(|child| Rc::ptr_eq(child, sibling))
            .unwrap_or(children.len())
    }

    /// Takes `target` out of its parent's children, counting the places looked through.
    fn detach(&self, target: &Handle) {
        if let Some(parent) = parent_of(target) {
            self.spent.shift(parent.children.borrow().len());
        }
        detach(target);
    }

    /// Puts `child` among the children of `parent`: before `sibling`, or last. Text
    /// next to text joins it.
    fn put(&self, parent: &Handle, child: NodeOrText<Handle>, sibling: Option<&Handle>) {
        let child = match child {
            NodeOrText::AppendText(text) => {
                let children = parent.children.borrow();
                let index = self.position(&children, sibling);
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
        self.detach(&child);
        child.parent.set(Some(Rc::downgrade(parent)));
        let depth = parent.depth.get().saturating_add(1);
        child.depth.set(depth);
        if let Data::Element { template, .. } = &child.data
            && let Some(template) = template.borrow().as_ref()
        {
            // What a template holds is as deep as the template.
            template.depth.set(depth);
        }
        self.spent.deepest.set(self.spent.deepest.get().max(depth));
        let mut children = parent.children.borrow_mut();
        let index = self.position(&children, sibling);
        children.insert(index, child);
    }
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
            template: RefCell::new(flags.template.then(|| node(Data::Document))),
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

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public: StrTendril,
        _system: StrTendril,
    ) {
    }

    fn get_template_contents(&self, target: &Handle) -> Handle {
        match &target.data {
            Data::Element { template, .. } => template
                .borrow()
                .as_ref()
                .map_or_else(|| node(Data::Document), Rc::clone),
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
            // A set, not a search of the kept for each: both may be long.
            let mut names: HashSet<QualName> = kept.iter().map(|attr| attr.name.clone()).collect();
            for attr in attrs {
                if names.insert(attr.name.clone()) {
                    kept.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Handle) {
        self.detach(target);
    }

    fn reparent_children(&self, node: &Handle, new_parent: &Handle) {
        let moved = std::mem::take(&mut *node.children.borrow_mut());
        self.spent.shift(moved.len());
        for child in &moved {
            child.parent.set(Some(Rc::downgrade(new_parent)));
        }
        new_parent.children.borrow_mut().extend(moved);
    }
}

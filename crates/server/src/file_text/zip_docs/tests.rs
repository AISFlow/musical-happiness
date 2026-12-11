use std::fmt::Write as _;
use std::io::Cursor;

use super::{
    DocxHandler, MAX_BOUND_PREFIXES, MAX_DECLARING_DEPTH, MAX_TAG_DECLS, WORDPROCESSING_ML,
};
use crate::file_text::normalize::TextCollector;
use crate::file_text::xml::{TagKind, TextMode, XmlHandler, parse_xml};

/// Forwards every XML callback to [`DocxHandler`] while recording the peak sizes of its
/// tracked namespace structures across the entire parse.
struct ObservingDocxHandler {
    inner: DocxHandler,
    max_open: usize,
    max_bound: usize,
    max_declared: usize,
}

impl ObservingDocxHandler {
    fn new() -> Self {
        Self {
            inner: DocxHandler::default(),
            max_open: 0,
            max_bound: 0,
            max_declared: 0,
        }
    }

    fn record(&mut self) {
        let (open, bound, declared) = self.inner.namespace_state_lens();
        self.max_open = self.max_open.max(open);
        self.max_bound = self.max_bound.max(bound);
        self.max_declared = self.max_declared.max(declared);
    }
}

impl XmlHandler for ObservingDocxHandler {
    fn on_start(&mut self, name: &str, kind: TagKind, out: &mut TextCollector) {
        self.record();
        self.inner.on_start(name, kind, out);
        self.record();
    }

    fn on_end(&mut self, name: &str, out: &mut TextCollector) {
        self.record();
        self.inner.on_end(name, out);
        self.record();
    }

    fn text_mode(&self) -> TextMode {
        self.inner.text_mode()
    }

    fn reads_namespaces(&self) -> bool {
        self.inner.reads_namespaces()
    }

    fn on_namespace(&mut self, prefix: &str, namespace: &str) {
        self.inner.on_namespace(prefix, namespace);
        self.record();
    }
}

/// Two million nested elements with no namespace declaration keep the handler's tracked
/// namespace state empty, and text after them is still extracted.
#[test]
fn deeply_nested_elements_without_declarations_keep_zero_namespace_state() {
    const NESTING: usize = 2_000_000;
    let mut xml = String::with_capacity(NESTING * 3 + 128);
    xml.push_str("<w:document><w:body>");
    for _ in 0..NESTING {
        xml.push_str("<a>");
    }
    xml.push_str("<w:p><w:r><w:t>after deep nesting</w:t></w:r></w:p>");
    xml.push_str("</w:body></w:document>");

    let mut budget = u64::try_from(xml.len()).expect("fits");
    let mut handler = ObservingDocxHandler::new();
    let mut out = TextCollector::new();
    parse_xml(
        Cursor::new(xml.as_bytes()),
        &mut budget,
        &mut handler,
        &mut out,
    );

    assert_eq!(
        handler.max_open, 0,
        "non-declaring elements must not push to open"
    );
    assert_eq!(handler.max_bound, 0, "no prefix was declared");
    assert_eq!(handler.max_declared, 0, "no attribute declared a namespace");
    assert_eq!(handler.inner.namespace_state_lens(), (0, 0, 0));
    assert_eq!(budget, 0, "the entire part should be read");
    let extracted = out.finish();
    assert!(
        extracted.text.contains("after deep nesting"),
        "{extracted:?}"
    );
}

/// One hundred thousand nested elements that each declare a fresh prefix (plus a tag with
/// more declarations than one tag may keep) never push the handler past its caps, and the
/// part is still read to its end.
#[test]
fn nested_elements_declaring_fresh_prefixes_stay_within_caps() {
    const NESTING: usize = 100_000;
    let word_ns = WORDPROCESSING_ML[0];
    let mut xml = String::with_capacity(NESTING * 32 + 8192);
    write!(xml, r#"<w:document xmlns:w="{word_ns}""#).expect("write");
    for i in 0..(MAX_TAG_DECLS + 32) {
        write!(xml, r#" xmlns:r{i}="urn:root:{i}""#).expect("write");
    }
    xml.push_str("><w:body>");
    for i in 0..NESTING {
        write!(xml, r#"<n xmlns:p{i}="urn:n:{i}">"#).expect("write");
    }
    // Past the caps, a fresh prefix binding to Word's namespace is ignored and falls back
    // to the undeclared-prefix rule, while the root's `w` still resolves.
    write!(
        xml,
        r#"<x xmlns:late="{word_ns}"><late:t>ignored past cap</late:t><w:p><w:r><w:t>tail</w:t></w:r></w:p></x>"#
    )
    .expect("write");
    for _ in 0..NESTING {
        xml.push_str("</n>");
    }
    xml.push_str("</w:body></w:document>");

    let mut budget = u64::try_from(xml.len()).expect("fits");
    let mut handler = ObservingDocxHandler::new();
    let mut out = TextCollector::new();
    parse_xml(
        Cursor::new(xml.as_bytes()),
        &mut budget,
        &mut handler,
        &mut out,
    );

    assert!(
        handler.max_open <= MAX_DECLARING_DEPTH,
        "open peaked at {} > {MAX_DECLARING_DEPTH}",
        handler.max_open
    );
    assert!(
        handler.max_bound <= MAX_BOUND_PREFIXES,
        "bound peaked at {} > {MAX_BOUND_PREFIXES}",
        handler.max_bound
    );
    assert!(
        handler.max_declared <= MAX_TAG_DECLS,
        "declared peaked at {} > {MAX_TAG_DECLS}",
        handler.max_declared
    );
    assert_eq!(
        handler.inner.namespace_state_lens(),
        (0, 0, 0),
        "all scopes should be cleaned up when their elements close"
    );
    assert_eq!(budget, 0, "the entire part should be read");
    let extracted = out.finish();
    assert!(
        extracted.text.contains("tail") && !extracted.text.contains("ignored past cap"),
        "{extracted:?}"
    );
}

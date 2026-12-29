//! The builder of the encoder: it walks the nodes of a body once and writes each as an
//! item of its client's chunk, the text of a paragraph with the marks around it.

use serde_json::{Map, Value};
use yrs::encoding::write::Write as _;
use yrs::updates::encoder::Encoder;
use yrs::{Any, ID, Number};

use super::super::{any_of, content_of, is_text, letters_of};
use super::item::{
    CONTENT_ANY, CONTENT_FORMAT, CONTENT_STRING, CONTENT_TYPE, EmittedRef, ItemSpec, ParentRef,
    TYPE_XML_ELEMENT, TYPE_XML_TEXT, encode_value_as_any,
};
use crate::reading::Holds;
use crate::schema::{self, Fallback};

use super::{BodyPlan, CacheMode, ChunkWriter, EncodedBody};

#[derive(Clone, PartialEq)]
enum MarkAttrs<'a> {
    Empty,
    Strings(&'a Map<String, Value>),
    Other(Any),
}

#[derive(Clone, PartialEq)]
struct MarkSpec<'a> {
    rank: usize,
    name: &'a str,
    attrs: MarkAttrs<'a>,
}

#[derive(Clone, Copy)]
enum SpanText<'a> {
    Single(&'a str),
    Joined(usize, usize),
}

struct TextSpan<'a> {
    text: SpanText<'a>,
    marks: (usize, usize),
}

#[derive(Clone, Copy)]
enum TextOp<'a> {
    Text(SpanText<'a>),
    OpenMark(usize),
    CloseMark(&'a str),
}

pub(super) struct WireBuilder<'doc> {
    writer: ChunkWriter,
    capture_top_ids: bool,
    top_level_ids: Vec<ID>,
    /// Reusable scratch buffers for `emit_text_stretch`.
    tmp_marks: Vec<MarkSpec<'doc>>,
    mark_pool: Vec<MarkSpec<'doc>>,
    spans: Vec<TextSpan<'doc>>,
    joined_buf: String,
    text_ops: Vec<TextOp<'doc>>,
    json_buf: Vec<u8>,
}

impl<'doc> WireBuilder<'doc> {
    pub(super) fn new(start_client: u64, plan: BodyPlan, mode: CacheMode) -> Self {
        Self {
            writer: ChunkWriter::new(start_client, plan, mode),
            capture_top_ids: mode == CacheMode::Full,
            top_level_ids: Vec::new(),
            tmp_marks: Vec::new(),
            mark_pool: Vec::new(),
            spans: Vec::new(),
            joined_buf: String::new(),
            text_ops: Vec::new(),
            json_buf: Vec::new(),
        }
    }

    /// Emits all children of `parent` in reverse (`push_front`) order so each child has
    /// `left == None` and `right == prev_head`.
    pub(super) fn emit_children(&mut self, parent: ParentRef, nodes: &'doc [Value]) {
        let is_root = matches!(parent, ParentRef::Root);
        let mut right: Option<EmittedRef> = None;
        let mut rest = nodes;
        while let Some(last) = rest.last() {
            let stretch = if is_text(last) {
                rest.iter().rev().take_while(|node| is_text(node)).count()
            } else {
                1
            };
            let (before, these) = rest.split_at(rest.len() - stretch);
            let emitted = match these {
                [node] if !is_text(node) => {
                    let elem = self.emit_element(parent, right, node);
                    if is_root && self.capture_top_ids {
                        self.top_level_ids.push(elem.id);
                    }
                    elem
                }
                texts => self.emit_text_stretch(parent, right, texts),
            };
            right = Some(emitted);
            rest = before;
        }
    }

    fn emit_element(
        &mut self,
        parent: ParentRef,
        right: Option<EmittedRef>,
        node: &'doc Value,
    ) -> EmittedRef {
        let kind = node.get("type").and_then(Value::as_str).unwrap_or_default();
        let elem = self.writer.emit_item(
            ItemSpec {
                parent,
                right,
                member: None,
                clock_len: 1,
                content_kind: CONTENT_TYPE,
                holds: Holds::Type,
                utf8_len: 0,
                has_non_bmp: false,
            },
            |enc| {
                enc.write_type_ref(TYPE_XML_ELEMENT);
                enc.write_string(kind);
            },
        );
        self.emit_children(ParentRef::Item(elem), content_of(node));
        let given = node.get("attrs");
        for attribute in schema::node_attributes(kind).unwrap_or(&[]) {
            let attr_spec = ItemSpec {
                parent: ParentRef::Item(elem),
                right: None,
                member: Some(attribute.name),
                clock_len: 1,
                content_kind: CONTENT_ANY,
                holds: Holds::Values,
                utf8_len: 0,
                has_non_bmp: false,
            };
            match given.and_then(|attrs| attrs.get(attribute.name)) {
                Some(value) => {
                    let mut complex = false;
                    self.writer.emit_item(attr_spec, |enc| {
                        enc.write_len(1);
                        complex = encode_value_as_any(enc, value);
                    });
                    if complex {
                        self.writer.needs_verify = true;
                    }
                }
                None => match attribute.fallback {
                    Fallback::None => {}
                    Fallback::Integer(number) => {
                        self.writer.emit_item(attr_spec, |enc| {
                            enc.write_len(1);
                            Any::Number(Number::Int(number)).encode(enc);
                        });
                    }
                    Fallback::Boolean(truth) => {
                        self.writer.emit_item(attr_spec, |enc| {
                            enc.write_len(1);
                            enc.write_u8(if truth { 120 } else { 121 });
                        });
                    }
                    Fallback::Text(text) => {
                        self.writer.emit_item(attr_spec, |enc| {
                            enc.write_len(1);
                            Any::from(text).encode(enc);
                        });
                    }
                },
            }
        }
        elem
    }

    /// Emits an `XmlText` and its coalesced runs + minimal format transitions in linear
    /// `O(N)` time using reverse (`push_front`) child order.
    fn emit_text_stretch(
        &mut self,
        parent: ParentRef,
        right: Option<EmittedRef>,
        nodes: &'doc [Value],
    ) -> EmittedRef {
        let text_ref = self.writer.emit_item(
            ItemSpec {
                parent,
                right,
                member: None,
                clock_len: 1,
                content_kind: CONTENT_TYPE,
                holds: Holds::Type,
                utf8_len: 0,
                has_non_bmp: false,
            },
            |enc| enc.write_type_ref(TYPE_XML_TEXT),
        );
        self.prepare_text_ops(nodes);
        let mut child_right: Option<EmittedRef> = None;
        for op_idx in (0..self.text_ops.len()).rev() {
            let emitted = match self.text_ops[op_idx] {
                TextOp::Text(span_text) => self.emit_text_leaf(text_ref, child_right, span_text),
                TextOp::OpenMark(mark_idx) => {
                    self.emit_format_open(text_ref, child_right, mark_idx)
                }
                TextOp::CloseMark(name) => self.writer.emit_item(
                    ItemSpec {
                        parent: ParentRef::Item(text_ref),
                        right: child_right,
                        member: None,
                        clock_len: 1,
                        content_kind: CONTENT_FORMAT,
                        holds: Holds::One,
                        utf8_len: 0,
                        has_non_bmp: false,
                    },
                    |enc| {
                        enc.write_key(name);
                        enc.write_string("null");
                    },
                ),
            };
            child_right = Some(emitted);
        }
        text_ref
    }

    fn emit_text_leaf(
        &mut self,
        text_ref: EmittedRef,
        right: Option<EmittedRef>,
        span_text: SpanText<'doc>,
    ) -> EmittedRef {
        let slice = match span_text {
            SpanText::Single(s) => s,
            SpanText::Joined(start, end) => &self.joined_buf[start..end],
        };
        let (utf16_len, has_non_bmp) = utf16_len_and_non_bmp(slice);
        let utf8_len = u32::try_from(slice.len()).unwrap_or(u32::MAX);
        self.writer.emit_item(
            ItemSpec {
                parent: ParentRef::Item(text_ref),
                right,
                member: None,
                clock_len: utf16_len,
                content_kind: CONTENT_STRING,
                holds: Holds::Letters,
                utf8_len,
                has_non_bmp,
            },
            |enc| enc.write_string(slice),
        )
    }

    fn emit_format_open(
        &mut self,
        text_ref: EmittedRef,
        right: Option<EmittedRef>,
        mark_idx: usize,
    ) -> EmittedRef {
        let spec = ItemSpec {
            parent: ParentRef::Item(text_ref),
            right,
            member: None,
            clock_len: 1,
            content_kind: CONTENT_FORMAT,
            holds: Holds::One,
            utf8_len: 0,
            has_non_bmp: false,
        };
        let mark = &self.mark_pool[mark_idx];
        let name = mark.name;
        match &mark.attrs {
            MarkAttrs::Empty => self.writer.emit_item(spec, |enc| {
                enc.write_key(name);
                enc.write_string("{}");
            }),
            MarkAttrs::Strings(map) => {
                self.json_buf.clear();
                let _ = serde_json::to_writer(&mut self.json_buf, *map);
                let json = self.json_buf.as_slice();
                self.writer.emit_item(spec, |enc| {
                    enc.write_key(name);
                    enc.write_var(json.len());
                    enc.write_all(json);
                })
            }
            MarkAttrs::Other(any) => {
                self.writer.needs_verify = true;
                self.writer.emit_item(spec, |enc| {
                    enc.write_key(name);
                    enc.write_json(any);
                })
            }
        }
    }

    /// Populates `self.text_ops` in visual left-to-right order for a stretch of text nodes,
    /// coalescing consecutive runs with identical marks and emitting minimal transitions.
    fn prepare_text_ops(&mut self, nodes: &'doc [Value]) {
        self.mark_pool.clear();
        self.spans.clear();
        self.joined_buf.clear();
        self.text_ops.clear();

        for node in nodes {
            let letters = letters_of(node);
            if letters.is_empty() {
                continue;
            }
            extract_marks(node, &mut self.tmp_marks);
            let same_as_prev = self.spans.last().is_some_and(|prev| {
                &self.mark_pool[prev.marks.0..prev.marks.1] == self.tmp_marks.as_slice()
            });
            if same_as_prev && let Some(prev) = self.spans.last_mut() {
                match &mut prev.text {
                    SpanText::Single(first) => {
                        let start = self.joined_buf.len();
                        self.joined_buf.push_str(first);
                        self.joined_buf.push_str(letters);
                        prev.text = SpanText::Joined(start, self.joined_buf.len());
                    }
                    SpanText::Joined(_, end) => {
                        self.joined_buf.push_str(letters);
                        *end = self.joined_buf.len();
                    }
                }
            } else {
                let m_start = self.mark_pool.len();
                self.mark_pool.append(&mut self.tmp_marks);
                let m_end = self.mark_pool.len();
                self.spans.push(TextSpan {
                    text: SpanText::Single(letters),
                    marks: (m_start, m_end),
                });
            }
        }

        let mut prev_range: (usize, usize) = (0, 0);
        for span in &self.spans {
            let prev = &self.mark_pool[prev_range.0..prev_range.1];
            let curr = &self.mark_pool[span.marks.0..span.marks.1];
            for pm in prev {
                if !curr.iter().any(|cm| cm.name == pm.name) {
                    self.text_ops.push(TextOp::CloseMark(pm.name));
                }
            }
            for (offset, cm) in curr.iter().enumerate() {
                let unchanged = prev
                    .iter()
                    .any(|pm| pm.name == cm.name && pm.attrs == cm.attrs);
                if !unchanged {
                    self.text_ops.push(TextOp::OpenMark(span.marks.0 + offset));
                }
            }
            self.text_ops.push(TextOp::Text(span.text));
            prev_range = span.marks;
        }
        for pm in &self.mark_pool[prev_range.0..prev_range.1] {
            self.text_ops.push(TextOp::CloseMark(pm.name));
        }
    }

    pub(super) fn finish(mut self) -> EncodedBody {
        self.top_level_ids.reverse();
        self.writer.finish(self.top_level_ids)
    }
}

fn extract_marks<'doc>(node: &'doc Value, out: &mut Vec<MarkSpec<'doc>>) {
    out.clear();
    let Some(marks) = node.get("marks").and_then(Value::as_array) else {
        return;
    };
    for mark in marks {
        let Some(name) = mark.get("type").and_then(Value::as_str) else {
            continue;
        };
        if out.iter().any(|existing| existing.name == name) {
            continue;
        }
        let Some(attrs) = mark_attrs_of(mark.get("attrs")) else {
            continue;
        };
        let rank = schema::mark_rank(name).unwrap_or(usize::MAX);
        out.push(MarkSpec { rank, name, attrs });
    }
    out.sort_unstable_by(|a, b| (a.rank, a.name).cmp(&(b.rank, b.name)));
}

fn mark_attrs_of(given: Option<&Value>) -> Option<MarkAttrs<'_>> {
    match given {
        None => Some(MarkAttrs::Empty),
        Some(Value::Null) => None,
        Some(Value::Object(map)) if map.is_empty() => Some(MarkAttrs::Empty),
        Some(Value::Object(map)) if map.values().all(Value::is_string) => {
            Some(MarkAttrs::Strings(map))
        }
        Some(other) => {
            let any = any_of(other);
            // `Any::Null` / `Undefined` / non-finite floats serialize to JSON `"null"`
            // and are deleted by `yrs::cleanup_text_fmt` and dropped by `read::marks_of`.
            if matches!(any, Any::Null | Any::Undefined)
                || matches!(any, Any::Number(Number::Float(f)) if !f.is_finite())
            {
                None
            } else {
                Some(MarkAttrs::Other(any))
            }
        }
    }
}

/// Computes `(utf16_len, has_non_bmp)` in one linear pass over UTF-8 bytes.
fn utf16_len_and_non_bmp(text: &str) -> (u32, bool) {
    if text.is_ascii() {
        return (u32::try_from(text.len()).unwrap_or(u32::MAX), false);
    }
    let mut len = 0_usize;
    let mut has_non_bmp = false;
    for &b in text.as_bytes() {
        len += usize::from(b & 0xc0 != 0x80);
        if b >= 0xf0 {
            len += 1;
            has_non_bmp = true;
        }
    }
    (u32::try_from(len).unwrap_or(u32::MAX), has_non_bmp)
}

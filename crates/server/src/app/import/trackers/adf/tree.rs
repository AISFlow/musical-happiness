//! An ADF document as a tree of what its Markdown shows, read leniently and held small.
//!
//! A node keeps its kind, its text, the one attribute its kind is written with, and its
//! marks. As the JSON is read, members of other shapes, media and extensions, and nodes
//! that show nothing are passed over, so a document costs what it shows, not what its
//! JSON holds; one of more than [`MOST_NODES`] nodes that show something is not read.

use std::fmt;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::Unread;
use super::members::{Lenient, Level, MarkList, Str, scalars_as_default};

/// The most nodes of a document read: twice what a body holds
/// ([`fvoci_model::BODY_MAX_NODES`]), so that no tree of one is larger than that allows.
pub(super) const MOST_NODES: usize = 2 * fvoci_model::BODY_MAX_NODES;

/// What a node is, of what its Markdown shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Kind {
    /// The document, a list item, a table row, and every kind not named here.
    #[default]
    Other,
    Paragraph,
    Heading,
    BulletList,
    OrderedList,
    TaskList,
    DecisionList,
    TaskItem,
    DecisionItem,
    CodeBlock,
    Blockquote,
    Panel,
    Expand,
    Rule,
    Table,
    /// A table's cell or header cell: kept however empty, so that cells keep their places.
    TableCell,
    Card,
    Text,
    HardBreak,
    Mention,
    Emoji,
    Status,
    Date,
    InlineCard,
    /// Media and extensions, which Jira keeps and nothing of which is written.
    Hidden,
}

impl Kind {
    fn of(name: &str) -> Self {
        match name {
            "paragraph" => Self::Paragraph,
            "heading" => Self::Heading,
            "bulletList" => Self::BulletList,
            "orderedList" => Self::OrderedList,
            "taskList" => Self::TaskList,
            "decisionList" => Self::DecisionList,
            "taskItem" => Self::TaskItem,
            "decisionItem" => Self::DecisionItem,
            "codeBlock" => Self::CodeBlock,
            "blockquote" => Self::Blockquote,
            "panel" => Self::Panel,
            "expand" | "nestedExpand" => Self::Expand,
            "rule" => Self::Rule,
            "table" => Self::Table,
            "tableCell" | "tableHeader" => Self::TableCell,
            "blockCard" | "embedCard" => Self::Card,
            "text" => Self::Text,
            "hardBreak" => Self::HardBreak,
            "mention" => Self::Mention,
            "emoji" => Self::Emoji,
            "status" => Self::Status,
            "date" => Self::Date,
            "inlineCard" => Self::InlineCard,
            "mediaSingle" | "mediaGroup" | "media" | "extension" | "bodiedExtension" => {
                Self::Hidden
            }
            _ => Self::Other,
        }
    }
}

/// The marks of a text a Markdown writes: code, strike, emphasis and strong.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Marks(u8);

impl Marks {
    pub(super) const CODE: Self = Self(1);
    pub(super) const STRIKE: Self = Self(2);
    pub(super) const EM: Self = Self(4);
    pub(super) const STRONG: Self = Self(8);

    pub(super) const fn has(self, mark: Self) -> bool {
        self.0 & mark.0 != 0
    }

    /// Adds the mark named `name`, where it is one a Markdown writes.
    pub(super) fn add(&mut self, name: &str) {
        self.0 |= match name {
            "code" => Self::CODE.0,
            "strike" => Self::STRIKE.0,
            "em" => Self::EM.0,
            "strong" => Self::STRONG.0,
            _ => 0,
        };
    }
}

/// A node of an ADF document.
#[derive(Debug, Default)]
pub(super) struct Node {
    pub(super) kind: Kind,
    /// A heading's level, 1 to 6.
    pub(super) level: u8,
    pub(super) marks: Marks,
    /// The text of a text node (or of any node that has one), `""` for none.
    pub(super) text: Box<str>,
    /// The attribute the node is written with, `""` for none: a panel's type, an
    /// expand's title, a task's state, a code block's language, a card's address, the
    /// text of a mention, emoji or status, a date's timestamp, a text's link.
    pub(super) attr: Box<str>,
    pub(super) content: Box<[Node]>,
}

impl Node {
    /// The document `json` (an object) as a tree; a value of another shape is none.
    ///
    /// # Errors
    ///
    /// Returns [`Unread::TooManyNodes`] as soon as more than [`MOST_NODES`] nodes that
    /// show something are read, and [`Unread::Malformed`] for JSON that is none.
    pub(super) fn read(json: &str) -> Result<Self, Unread> {
        let mut count = 0;
        let mut reader = serde_json::Deserializer::from_str(json);
        match NodeSeed(&mut count).deserialize(&mut reader) {
            Ok(node) => Ok(node.unwrap_or_default()),
            Err(_) if count > MOST_NODES => Err(Unread::TooManyNodes),
            Err(error) => Err(Unread::Malformed(error)),
        }
    }

    /// Whether the node shows anything where it stands.
    fn shows(&self) -> bool {
        match self.kind {
            Kind::Hidden => false,
            Kind::Rule
            | Kind::HardBreak
            | Kind::Heading
            | Kind::CodeBlock
            | Kind::Panel
            | Kind::Expand
            | Kind::TableCell
            | Kind::TaskItem
            | Kind::DecisionItem
            | Kind::Mention => true,
            Kind::Card | Kind::InlineCard | Kind::Emoji | Kind::Status | Kind::Date => {
                !self.attr.is_empty()
            }
            _ => !self.text.is_empty() || !self.content.is_empty(),
        }
    }
}

/// The members of a node that are read.
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "lowercase")]
enum Member {
    Type,
    Text,
    Attrs,
    Marks,
    Content,
    #[serde(other)]
    Other,
}

/// The attributes a node may be written with.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Attrs {
    level: Level,
    #[serde(rename = "panelType")]
    panel_type: Str,
    title: Str,
    state: Str,
    language: Str,
    url: Str,
    text: Str,
    #[serde(rename = "shortName")]
    short_name: Str,
    timestamp: Str,
}

/// Reads a node, counted in `.0`; `None` for a value of another shape or a node that
/// shows nothing.
struct NodeSeed<'a>(&'a mut usize);

impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
    type Value = Option<Node>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for NodeSeed<'_> {
    type Value = Option<Node>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a node of an ADF document")
    }

    scalars_as_default!();

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut node = Node::default();
        let mut attrs = Attrs::default();
        let mut href = None;
        while let Some(member) = map.next_key::<Member>()? {
            match member {
                Member::Type => {
                    if let Some(name) = map.next_value::<Str>()?.0 {
                        node.kind = Kind::of(&name);
                    }
                }
                Member::Text => {
                    node.text = map.next_value::<Str>()?.0.unwrap_or_default().into();
                }
                Member::Attrs => attrs = map.next_value::<Lenient<Attrs>>()?.0,
                Member::Marks => {
                    let marks = map.next_value::<MarkList>()?;
                    node.marks = marks.marks;
                    href = marks.href;
                }
                Member::Content => node.content = map.next_value_seed(ContentSeed(self.0))?,
                Member::Other => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        let level = attrs.level.0.unwrap_or(1).clamp(1, 6);
        node.level = u8::try_from(level).unwrap_or(1);
        let attr = match node.kind {
            Kind::Panel => attrs.panel_type.0,
            Kind::Expand => attrs.title.0,
            Kind::TaskItem => attrs.state.0,
            Kind::CodeBlock => attrs.language.0,
            Kind::Card | Kind::InlineCard => attrs.url.0,
            Kind::Mention | Kind::Status => attrs.text.0,
            Kind::Emoji => attrs
                .text
                .0
                .filter(|text| !text.is_empty())
                .or(attrs.short_name.0),
            Kind::Date => attrs.timestamp.0,
            Kind::Text => href,
            _ => None,
        };
        node.attr = attr.unwrap_or_default().into();
        if !node.shows() {
            return Ok(None);
        }
        *self.0 += 1;
        if *self.0 > MOST_NODES {
            return Err(de::Error::custom(Unread::TooManyNodes));
        }
        Ok(Some(node))
    }
}

/// Reads the content of a node: its nodes that show something, counted in `.0`.
struct ContentSeed<'a>(&'a mut usize);

impl<'de> DeserializeSeed<'de> for ContentSeed<'_> {
    type Value = Box<[Node]>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ContentSeed<'_> {
    type Value = Box<[Node]>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the nodes of a node")
    }

    scalars_as_default!();

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut nodes = Vec::new();
        while let Some(node) = seq.next_element_seed(NodeSeed(&mut *self.0))? {
            nodes.extend(node);
        }
        Ok(nodes.into_boxed_slice())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Box::default())
    }
}

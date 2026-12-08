//! `entities.xml` of a Confluence XML space export: the objects Hibernate wrote, each
//! `<object class="…">` with its `<id>`, its `<property name="…">` values (text, or a
//! reference `<id>` to another object) and collections. Of them the space, its pages,
//! their bodies (storage format), attachments and comments are kept, and the users
//! comments name. A page, attachment or comment that is a former version of another
//! (`originalVersion`) or not current (`contentStatus` of `draft` or `deleted`) is left
//! out.
//!
//! The file is read with `quick-xml`, which resolves no entity but XML's five and the
//! numeric ones: a document type (`<!DOCTYPE`, where an external entity would be
//! declared) is refused, and so is any other entity.

use std::collections::HashMap;

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::super::trackers::text::parse_millis;
use crate::error::AppError;

/// The classes of objects read; every other object is passed over.
const KEPT: [&str; 6] = [
    "Space",
    "Page",
    "BodyContent",
    "Attachment",
    "Comment",
    "ConfluenceUserImpl",
];

/// A page of the space as it stands now.
#[derive(Debug, Default, Clone)]
pub(crate) struct XmlPage {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) parent: Option<String>,
    pub(crate) position: Option<i64>,
    /// Its body, in the storage format (XHTML).
    pub(crate) body: String,
}

/// An attachment of a page as it stands now.
#[derive(Debug, Default, Clone)]
pub(crate) struct XmlAttachment {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) page: String,
}

/// A comment on a page.
#[derive(Debug, Default, Clone)]
pub(crate) struct XmlComment {
    pub(crate) page: String,
    pub(crate) author: String,
    pub(crate) created_at: Option<i64>,
    /// Its body, in the storage format.
    pub(crate) body: String,
}

/// What `entities.xml` says of a space.
#[derive(Debug, Default)]
pub(crate) struct Entities {
    pub(crate) space_name: Option<String>,
    pub(crate) pages: Vec<XmlPage>,
    pub(crate) attachments: Vec<XmlAttachment>,
    pub(crate) comments: Vec<XmlComment>,
    /// How many pages, attachments and comments were left out as former versions,
    /// drafts or deleted.
    pub(crate) left_out: usize,
}

/// A value of a property: text, or the identifier of another object.
#[derive(Debug, Clone)]
enum Value {
    Text(String),
    Ref(String),
}

#[derive(Debug, Default)]
struct Object {
    class: String,
    id: String,
    properties: HashMap<String, Value>,
}

impl Object {
    fn text(&self, name: &str) -> Option<&str> {
        match self.properties.get(name)? {
            Value::Text(text) => Some(text.as_str()),
            Value::Ref(_) => None,
        }
    }

    fn reference(&self, name: &str) -> Option<&str> {
        match self.properties.get(name)? {
            Value::Ref(id) => Some(id.as_str()),
            Value::Text(_) => None,
        }
    }

    /// Whether this is what a space shows now: no former version, neither a draft nor
    /// deleted.
    fn is_current(&self) -> bool {
        self.reference("originalVersion").is_none_or(str::is_empty)
            && self
                .text("contentStatus")
                .is_none_or(|status| status.trim().eq_ignore_ascii_case("current"))
    }
}

/// Where the reader is within an object.
#[derive(Debug, Default)]
enum Field {
    #[default]
    None,
    /// Its `<id>`, the text read so far.
    Id(String),
    /// A `<property name="…">`, the text read so far, and whether the reader is in its
    /// reference `<id>`.
    Property {
        name: String,
        text: String,
        reference: Option<String>,
        in_id: bool,
    },
    /// Anything else of it (a collection).
    Other,
}

/// Reads `entities.xml`.
///
/// # Errors
///
/// Returns 400 for XML that is not well formed, has a document type, or names an
/// entity XML does not declare.
pub(crate) fn read_entities(xml: &str) -> Result<Entities, AppError> {
    let objects = read_objects(xml)?;
    Ok(gather(objects))
}

fn bad_xml(error: impl std::fmt::Display) -> AppError {
    AppError::bad_request(format_args!(
        "entities.xml of the export cannot be read: {error}"
    ))
}

fn attribute(start: &BytesStart<'_>, name: &str) -> Result<Option<String>, AppError> {
    let Some(found) = start.try_get_attribute(name).map_err(bad_xml)? else {
        return Ok(None);
    };
    let value = found
        .normalized_value(XmlVersion::Implicit1_0)
        .map_err(bad_xml)?;
    Ok(Some(value.into_owned()))
}

fn read_objects(xml: &str) -> Result<Vec<Object>, AppError> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = true;
    let mut objects = Vec::new();
    let mut depth = 0_usize;
    let mut object: Option<Object> = None;
    let mut field = Field::None;
    loop {
        match reader.read_event().map_err(bad_xml)? {
            Event::DocType(_) => {
                return Err(AppError::bad_request(
                    "entities.xml of the export declares a document type (<!DOCTYPE>), \
                     which is refused",
                ));
            }
            Event::Start(start) => {
                depth += 1;
                open(&start, depth, &mut object, &mut field)?;
            }
            Event::Empty(start) => {
                open(&start, depth + 1, &mut object, &mut field)?;
                close(depth + 1, &mut object, &mut field, &mut objects);
            }
            Event::End(_) => {
                close(depth, &mut object, &mut field, &mut objects);
                depth = depth.saturating_sub(1);
            }
            Event::Text(text) => {
                let text = text.xml_content(XmlVersion::Implicit1_0).map_err(bad_xml)?;
                push_text(&mut field, &text);
            }
            Event::CData(data) => {
                let data = data.xml_content(XmlVersion::Implicit1_0).map_err(bad_xml)?;
                push_text(&mut field, &data);
            }
            Event::GeneralRef(reference) => {
                let character = reference.resolve_char_ref().map_err(bad_xml)?;
                let name = reference.decode().map_err(bad_xml)?;
                let text = character
                    .map(String::from)
                    .or_else(|| resolve_predefined_entity(&name).map(str::to_owned))
                    .ok_or_else(|| bad_xml(format_args!("the entity &{name}; is not declared")))?;
                push_text(&mut field, &text);
            }
            Event::Eof => break,
            Event::Decl(_) | Event::PI(_) | Event::Comment(_) => {}
        }
    }
    Ok(objects)
}

fn open(
    start: &BytesStart<'_>,
    depth: usize,
    object: &mut Option<Object>,
    field: &mut Field,
) -> Result<(), AppError> {
    let name = start.local_name();
    let name = name.as_ref();
    match depth {
        2 if name == b"object" => {
            let class = attribute(start, "class")?.unwrap_or_default();
            *object = KEPT.contains(&class.as_str()).then(|| Object {
                class,
                ..Object::default()
            });
        }
        3 if object.is_some() => {
            *field = match name {
                b"id" => Field::Id(String::new()),
                b"property" => Field::Property {
                    name: attribute(start, "name")?.unwrap_or_default(),
                    text: String::new(),
                    reference: None,
                    in_id: false,
                },
                _ => Field::Other,
            };
        }
        4 if name == b"id" => {
            if let Field::Property {
                in_id, reference, ..
            } = field
            {
                *in_id = true;
                *reference = Some(String::new());
            }
        }
        _ => {}
    }
    Ok(())
}

fn push_text(field: &mut Field, text: &str) {
    match field {
        Field::Property {
            text: held,
            reference,
            in_id,
            ..
        } => match reference {
            Some(id) if *in_id => id.push_str(text),
            _ => held.push_str(text),
        },
        Field::Id(id) => id.push_str(text),
        Field::None | Field::Other => {}
    }
}

fn close(depth: usize, object: &mut Option<Object>, field: &mut Field, objects: &mut Vec<Object>) {
    match depth {
        4 => {
            if let Field::Property { in_id, .. } = field {
                *in_id = false;
            }
        }
        3 => {
            let Some(object) = object.as_mut() else {
                return;
            };
            match std::mem::take(field) {
                Field::Id(id) => id.trim().clone_into(&mut object.id),
                Field::Property {
                    name,
                    text,
                    reference,
                    ..
                } => {
                    let value = match reference {
                        Some(id) => Value::Ref(id.trim().to_owned()),
                        None => Value::Text(text),
                    };
                    object.properties.insert(name, value);
                }
                Field::None | Field::Other => {}
            }
        }
        2 => {
            if let Some(object) = object.take()
                && !object.id.is_empty()
            {
                objects.push(object);
            }
        }
        _ => {}
    }
}

/// The space, pages, attachments and comments of `objects`.
fn gather(objects: Vec<Object>) -> Entities {
    let mut entities = Entities::default();
    let mut users: HashMap<String, String> = HashMap::new();
    // The body of each page or comment: its storage format, which is `bodyType` 2.
    let mut bodies: HashMap<String, (bool, String)> = HashMap::new();
    let mut kept = Vec::with_capacity(objects.len());
    for mut object in objects {
        match object.class.as_str() {
            "ConfluenceUserImpl" => {
                if let Some(name) = object.text("name").or_else(|| object.text("lowerName")) {
                    users.insert(object.id.clone(), name.trim().to_owned());
                }
            }
            "BodyContent" => {
                let Some(content) = object.reference("content").map(str::to_owned) else {
                    continue;
                };
                let storage = object
                    .text("bodyType")
                    .is_none_or(|kind| kind.trim() == "2");
                let Some(Value::Text(body)) = object.properties.remove("body") else {
                    continue;
                };
                match bodies.get(&content) {
                    Some((true, _)) if !storage => {}
                    _ => {
                        bodies.insert(content, (storage, body));
                    }
                }
            }
            "Space" if entities.space_name.is_none() => {
                entities.space_name = object.text("name").map(|name| name.trim().to_owned());
            }
            "Page" | "Attachment" | "Comment" => kept.push(object),
            _ => {}
        }
    }
    for object in kept {
        if !object.is_current() {
            entities.left_out += 1;
            continue;
        }
        let container = object
            .reference("containerContent")
            .or_else(|| object.reference("content"))
            .or_else(|| object.reference("page"))
            .or_else(|| object.reference("owner"))
            .unwrap_or_default()
            .to_owned();
        match object.class.as_str() {
            "Page" => entities.pages.push(XmlPage {
                title: object.text("title").unwrap_or_default().trim().to_owned(),
                parent: object.reference("parent").map(str::to_owned),
                position: object
                    .text("position")
                    .and_then(|at| at.trim().parse().ok()),
                body: bodies.remove(&object.id).map_or_default(|(_, body)| body),
                id: object.id,
            }),
            "Attachment" => entities.attachments.push(XmlAttachment {
                name: object
                    .text("title")
                    .or_else(|| object.text("fileName"))
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                page: container,
                id: object.id,
            }),
            _ => entities.comments.push(XmlComment {
                page: container,
                author: object
                    .reference("creator")
                    .and_then(|user| users.get(user))
                    .cloned()
                    .unwrap_or_default(),
                created_at: object.text("creationDate").and_then(parse_millis),
                body: bodies.remove(&object.id).map_or_default(|(_, body)| body),
            }),
        }
    }
    entities
}

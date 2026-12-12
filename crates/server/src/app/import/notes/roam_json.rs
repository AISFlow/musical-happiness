//! Roam's JSON read straight into the outlines of its pages. Each page and each block is
//! counted, and what it holds taken from the export's [`Held`], as it is read: an export
//! refused for its size is refused before it is held. A page's blocks are laid out in
//! order as they come, each block before its children.

use std::fmt;
use std::mem::size_of;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::super::held::Held;
use super::outline::OutlineBlock;
use super::outliners::OutlinePage;
use super::roam::{daily_date, uid_date};
use crate::error::{AppError, Reason};

/// Why a Roam JSON was not read.
#[derive(Debug)]
pub(super) enum Unread {
    /// It is not an export of Roam: where it is one file of many, it is passed over.
    NotRoam(String),
    /// It holds more than the import may: the import fails.
    Refused(AppError),
}

/// The pages of the Roam JSON `bytes`, at most `most_pages` of them, what they hold taken
/// from `held`.
///
/// # Errors
///
/// [`Unread::NotRoam`] where the JSON is not of Roam's shape, [`Unread::Refused`] once
/// `held` is spent or past `most_pages`.
pub(super) fn read_pages(
    bytes: &[u8],
    held: &mut Held,
    most_pages: usize,
) -> Result<Vec<OutlinePage>, Unread> {
    let mut count = Count {
        held,
        pages_left: most_pages,
        most_pages,
        refused: None,
    };
    let mut json = serde_json::Deserializer::from_slice(bytes);
    let read = Pages { count: &mut count }
        .deserialize(&mut json)
        .and_then(|pages| json.end().map(|()| pages));
    read.map_err(|error| match count.refused.take() {
        Some(refused) => Unread::Refused(refused),
        None => Unread::NotRoam(error.to_string()),
    })
}

/// What a reading has counted, and why it was refused if it was.
struct Count<'h> {
    held: &'h mut Held,
    pages_left: usize,
    most_pages: usize,
    refused: Option<AppError>,
}

impl Count<'_> {
    /// Takes `bytes` from what may be held; once it is spent, the reading stops.
    fn take<E: de::Error>(&mut self, bytes: usize) -> Result<(), E> {
        self.held
            .take(bytes)
            .map_err(|spent| self.refuse(spent.into()))
    }

    /// Counts a page, and takes what it holds itself.
    fn page<E: de::Error>(&mut self) -> Result<(), E> {
        let Some(left) = self.pages_left.checked_sub(1) else {
            let most = self.most_pages;
            let error = AppError::too_large(
                format_args!("the Roam export holds more than the {most} pages an import makes"),
                u64::try_from(most).unwrap_or(u64::MAX),
            )
            .with_reason(Reason::ArchiveTooLarge);
            return Err(self.refuse(error));
        };
        self.pages_left = left;
        self.take(size_of::<OutlinePage>())
    }

    fn refuse<E: de::Error>(&mut self, error: AppError) -> E {
        let message = error.to_string();
        self.refused = Some(error);
        E::custom(message)
    }
}

#[derive(Deserialize)]
#[serde(field_identifier)]
enum PageField {
    #[serde(rename = "title")]
    Title,
    #[serde(rename = "uid")]
    Uid,
    #[serde(rename = "children")]
    Children,
    #[serde(rename = "create-time")]
    CreateTime,
    #[serde(rename = "edit-time")]
    EditTime,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(field_identifier)]
enum BlockField {
    #[serde(rename = "string")]
    Text,
    #[serde(rename = "uid")]
    Uid,
    #[serde(rename = "heading")]
    Heading,
    #[serde(rename = "children")]
    Children,
    #[serde(other)]
    Other,
}

/// The list of pages an export is.
struct Pages<'c, 'h> {
    count: &'c mut Count<'h>,
}

impl<'de> DeserializeSeed<'de> for Pages<'_, '_> {
    type Value = Vec<OutlinePage>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Pages<'_, '_> {
    type Value = Vec<OutlinePage>;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a list of Roam's pages")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut pages: A) -> Result<Self::Value, A::Error> {
        let mut read = Vec::new();
        while let Some(page) = pages.next_element_seed(Page { count: self.count })? {
            read.push(page);
        }
        Ok(read)
    }
}

/// One page: its title, its blocks, and the times it was made and changed.
struct Page<'c, 'h> {
    count: &'c mut Count<'h>,
}

impl<'de> DeserializeSeed<'de> for Page<'_, '_> {
    type Value = OutlinePage;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Page<'_, '_> {
    type Value = OutlinePage;

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a page of Roam")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<Self::Value, A::Error> {
        self.count.page()?;
        let mut page = OutlinePage::default();
        let mut uid: Option<String> = None;
        while let Some(field) = fields.next_key()? {
            match field {
                PageField::Title => {
                    let title: String = fields.next_value()?;
                    self.count.take(title.len())?;
                    page.title = without_nul(title);
                }
                PageField::Uid => uid = fields.next_value()?,
                PageField::Children => {
                    let out = &mut page.outline.blocks;
                    let count = &mut *self.count;
                    fields.next_value_seed(Blocks {
                        count,
                        out,
                        depth: 0,
                    })?;
                }
                PageField::CreateTime => page.created = fields.next_value()?,
                PageField::EditTime => page.updated = fields.next_value()?,
                PageField::Other => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        page.outline.blocks.shrink_to_fit();
        page.created = page.created.filter(|ms| *ms > 0);
        page.updated = page.updated.filter(|ms| *ms > 0);
        page.day = daily_date(&page.title).or_else(|| uid.as_deref().and_then(uid_date));
        Ok(page)
    }
}

/// The blocks of a page, or the children of a block, `depth` deep, laid out in `out`.
struct Blocks<'c, 'h, 'o> {
    count: &'c mut Count<'h>,
    out: &'o mut Vec<OutlineBlock>,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Blocks<'_, '_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Blocks<'_, '_, '_> {
    type Value = ();

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a list of Roam's blocks")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut blocks: A) -> Result<(), A::Error> {
        loop {
            let block = Block {
                count: &mut *self.count,
                out: &mut *self.out,
                depth: self.depth,
            };
            if blocks.next_element_seed(block)?.is_none() {
                return Ok(());
            }
        }
    }
}

/// One block, laid out in `out` before its children.
struct Block<'c, 'h, 'o> {
    count: &'c mut Count<'h>,
    out: &'o mut Vec<OutlineBlock>,
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Block<'_, '_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<(), D::Error> {
        json.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Block<'_, '_, '_> {
    type Value = ();

    fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("a block of Roam")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<(), A::Error> {
        self.count.take(size_of::<OutlineBlock>())?;
        let at = self.out.len();
        self.out.push(OutlineBlock {
            depth: self.depth,
            ..OutlineBlock::default()
        });
        while let Some(field) = fields.next_key()? {
            match field {
                BlockField::Text => {
                    let text: String = fields.next_value()?;
                    self.count.take(text.len())?;
                    self.out[at].text = without_nul(text);
                }
                BlockField::Uid => {
                    let uid: Option<String> = fields.next_value()?;
                    self.count.take(uid.as_ref().map_or(0, String::len))?;
                    self.out[at].uid = uid;
                }
                BlockField::Heading => {
                    let heading: Option<u8> = fields.next_value()?;
                    self.out[at].heading = heading.filter(|level| *level > 0);
                }
                BlockField::Children => {
                    let (count, out) = (&mut *self.count, &mut *self.out);
                    let depth = self.depth + 1;
                    fields.next_value_seed(Blocks { count, out, depth })?;
                }
                BlockField::Other => {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(())
    }
}

/// `text` without U+0000, which the JSON was checked for before it was read.
fn without_nul(text: String) -> String {
    if text.contains('\0') {
        text.replace('\0', "")
    } else {
        text
    }
}

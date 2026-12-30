//! Pages of a wiki: a page as its operations give and take it, where it stands among
//! its siblings, and a page as its wiki's tree lists it.
//!
//! A page is a block of the type `page` ([`crate::BlockType::Page`]) of a wiki
//! ([`crate::ContainerKind::Wiki`]): its title is the block's, its text the block's body,
//! and its icon and its place among the pages of the same parent are among the block's
//! fields ([`PAGE_ICON_FIELD`], [`PAGE_ORDER_FIELD`]).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::body::{Body, BodyChange};
use crate::body_markdown::ComplexBlock;
use crate::card::{ICON_OF_SEVERAL, is_icon};
use crate::refusal::{RefusalReason, Refusals};
use crate::{BLOCK_TITLE_MAX_CHARS, Block, BlockPatch, JsonMap};

/// The field of a page that holds its icon, usually one emoji: a string.
pub const PAGE_ICON_FIELD: &str = "icon";

/// The field of a page that holds its place among the pages of the same parent
/// ([`order_between`]): a string. Siblings are listed by it, and by identifier where
/// two have the same.
pub const PAGE_ORDER_FIELD: &str = "order";

/// The digits of an order, least first. They are in the order of their bytes, so that
/// the server's comparison and a client's comparison of strings agree.
pub(crate) const DIGITS: &[u8; 62] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// How many digits there are: one more than the index of the greatest.
const BASE: usize = DIGITS.len();

/// Why two orders have no order between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum OrderError {
    /// An order is empty, holds a character that is no digit of an order, or ends in
    /// the least digit: [`order_between`] made none like it.
    #[error("an order is not one the server made")]
    Malformed,
    /// The first order is not before the second.
    #[error("the first order is not before the second")]
    NotInOrder,
}

/// An order between `before` and `after`: after `before` (`None` for nothing before
/// it, the first place) and before `after` (`None` for nothing after it, the last
/// place). Orders compare as strings.
///
/// An order is a fraction written in the digits `0-9A-Za-z` without its last zeros, so
/// there is always one between two that differ. At an end it steps by one digit, which
/// keeps the orders of pages added one after another at the end, or at the start,
/// short: one more character about every sixty pages. Between two it goes half way.
///
/// # Errors
///
/// Returns [`OrderError::Malformed`] for a bound that is no order this function makes,
/// and [`OrderError::NotInOrder`] unless `before` is less than `after`.
pub fn order_between(before: Option<&str>, after: Option<&str>) -> Result<String, OrderError> {
    let low = before.map(digits_of).transpose()?;
    let high = after.map(digits_of).transpose()?;
    let made = match (low, high) {
        (None, None) => vec![BASE / 2],
        (Some(low), None) => step_above(&low),
        (None, Some(high)) => step_below(&high),
        (Some(low), Some(high)) if low < high => halfway(&low, &high),
        (Some(_), Some(_)) => return Err(OrderError::NotInOrder),
    };
    Ok(made
        .into_iter()
        .map(|digit| char::from(DIGITS[digit]))
        .collect())
}

/// The greatest digit.
const TOP: usize = BASE - 1;

/// An order above `low` with nothing above it: `low` up to its first digit that is
/// not the greatest, and that digit one up.
fn step_above(low: &[usize]) -> Vec<usize> {
    let at_top = low.iter().take_while(|digit| **digit == TOP).count();
    let mut made = low[..at_top].to_vec();
    made.push(low.get(at_top).copied().unwrap_or(0) + 1);
    made
}

/// An order below `high` with nothing below it: `high` up to its first digit that is
/// not zero, and that digit one down; below a one, a zero and then the greatest digit,
/// which leaves the next step down its room.
fn step_below(high: &[usize]) -> Vec<usize> {
    let zeros = high.iter().take_while(|digit| **digit == 0).count();
    let mut made = high[..zeros].to_vec();
    // An order does not end in a zero, so it has a digit after them.
    match high.get(zeros).copied().unwrap_or(1) {
        1 => made.extend([0, TOP]),
        digit => made.push(digit - 1),
    }
    made
}

/// An order between `low` and `high`, where `low` is less than `high`.
fn halfway(low: &[usize], high: &[usize]) -> Vec<usize> {
    let digit_of = |digits: &[usize], place: usize| digits.get(place).copied().unwrap_or(0);
    // Where the two first differ, `low` taken as going on in zeros: `high` has a digit
    // there, being the greater and not ending in a zero.
    let mut place = 0;
    while high.get(place) == Some(&digit_of(low, place)) {
        place += 1;
    }
    let (below, above) = (digit_of(low, place), digit_of(high, place));
    let mut made = high[..place].to_vec();
    if above - below > 1 {
        made.push(usize::midpoint(below, above));
    } else if high.len() > place + 1 {
        // Digits that follow each other: `high` cut here is between the two.
        made.push(above);
    } else {
        // And `high` ends here: the order goes on from `low`, half way to the top.
        made.push(below);
        let rest = low.get(place + 1..).unwrap_or_default();
        let at_top = rest.iter().take_while(|digit| **digit == TOP).count();
        made.extend(&rest[..at_top]);
        made.push(usize::midpoint(digit_of(rest, at_top) + 1, BASE));
    }
    made
}

/// Whether `field` in `fields` is an order: a string [`order_between`] takes as a bound.
pub(crate) fn is_order_field(fields: &JsonMap, field: &str) -> bool {
    matches!(fields.0.get(field), Some(Value::String(s)) if is_order(s))
}

/// Whether `order` is an order [`order_between`] takes as a bound: one it made.
#[must_use]
pub fn is_order(order: &str) -> bool {
    digits_of(order).is_ok()
}

/// The digits of an order as their indices in [`DIGITS`].
fn digits_of(order: &str) -> Result<Vec<usize>, OrderError> {
    let digits: Vec<usize> = order
        .bytes()
        .map(|byte| DIGITS.iter().position(|digit| *digit == byte))
        .collect::<Option<_>>()
        .ok_or(OrderError::Malformed)?;
    match digits.last() {
        Some(last) if *last != 0 => Ok(digits),
        _ => Err(OrderError::Malformed),
    }
}

/// The text of a field of a block; empty if the block has none, or one that is no text.
pub(crate) fn text_field(fields: &JsonMap, field: &str) -> String {
    fields.get_str(field).unwrap_or_default().to_owned()
}

/// A page as the tree of its wiki lists it: without its body.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct PageNode {
    /// The page's identifier.
    pub id: String,
    /// The identifier of the page it is below; empty for a page at the top of its wiki.
    pub parent_id: String,
    /// The page's title.
    pub title: String,
    /// The page's icon, at most one grapheme; empty for none.
    pub icon: String,
    /// The page's place among the pages of the same parent: they are listed by it as
    /// strings compare (by code unit, not by a locale), and by `id` where two have the
    /// same. The server makes it; a client reads it only to sort.
    pub order: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// What the tree lists of the page that the block is.
impl From<Block> for PageNode {
    fn from(block: Block) -> Self {
        Self {
            icon: text_field(&block.fields, PAGE_ICON_FIELD),
            order: text_field(&block.fields, PAGE_ORDER_FIELD),
            id: block.id,
            parent_id: block.parent_id,
            title: block.title,
            created_at: block.created_at,
            updated_at: block.updated_at,
        }
    }
}

/// Puts pages in the order their tree lists them in: by [`PageNode::order`], and by
/// identifier where two have the same.
pub fn sort_pages(pages: &mut [PageNode]) {
    pages.sort_by(|one, other| (&one.order, &one.id).cmp(&(&other.order, &other.id)));
}

/// A page of a wiki.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct Page {
    /// The page's identifier.
    pub id: String,
    /// The identifier of the wiki the page is of.
    pub wiki_id: String,
    /// The identifier of the page it is below; empty for a page at the top of its wiki.
    pub parent_id: String,
    /// The page's title.
    pub title: String,
    /// The page's icon, at most one grapheme; empty for none.
    pub icon: String,
    /// The page's place among the pages of the same parent, as in the tree
    /// (`getPageTree`).
    pub order: String,
    /// The page's body; `null` for a page without one, and where it is read in Markdown
    /// (`bodyMarkdown`).
    pub body: Option<Body>,
    /// The identifier of the user who made the page.
    pub created_by: String,
    /// The identifier of the user who last changed the page.
    pub modified_by: String,
    /// Creation time in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// Last modification time in milliseconds since the Unix epoch: what `readAt` of a
    /// change of the page names.
    pub updated_at: i64,
    /// The body in Markdown, as `getPage` with `format=markdown` gives it in place of
    /// `body`, left out otherwise; written as a card's `bodyMarkdown` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub body_markdown: Option<String>,
    /// With `bodyMarkdown`: whether the body has blocks its Markdown does not hold as
    /// they are (`complexBlocks`).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub has_complex_blocks: Option<bool>,
    /// With `bodyMarkdown`: the blocks it does not hold as they are, in the order of
    /// the body.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub complex_blocks: Option<Vec<ComplexBlock>>,
}

impl From<Block> for Page {
    /// The page that the block of a page is.
    fn from(block: Block) -> Self {
        Self {
            icon: text_field(&block.fields, PAGE_ICON_FIELD),
            order: text_field(&block.fields, PAGE_ORDER_FIELD),
            id: block.id,
            wiki_id: block.container_id,
            parent_id: block.parent_id,
            title: block.title,
            body: block.body,
            created_by: block.created_by,
            modified_by: block.modified_by,
            created_at: block.created_at,
            updated_at: block.updated_at,
            body_markdown: None,
            has_complex_blocks: None,
            complex_blocks: None,
        }
    }
}

/// A page in the trash, at the top of what went with it, as the trash of a wiki lists
/// it: `restorePage` brings it back with the pages below it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase")]
pub struct DeletedPage {
    /// The page's identifier.
    pub id: String,
    /// The page's title when it was deleted.
    pub title: String,
    /// The page's icon when it was deleted; empty for none.
    pub icon: String,
    /// The page it was below; empty for one at the top of the wiki. It may be gone: the
    /// page then comes back at the top.
    pub parent_id: String,
    /// When it was deleted, in milliseconds since the Unix epoch.
    pub deleted_at: i64,
    /// Who deleted it, who may no longer exist; empty if not known.
    pub deleted_by: String,
    /// How many pages below it went with it, and come back with it.
    pub below: u32,
}

/// A page to make, but for its body, which is checked apart from the rest.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewPage {
    /// The page's title (at most 16,383 characters). Left out, empty.
    pub title: String,
    /// The page's icon, at most one grapheme. Left out, none.
    pub icon: String,
    /// The identifier of the page it goes below: a page of the same wiki. Left out or
    /// empty, the page is at the top of the wiki.
    pub parent_id: String,
    /// The identifier of the page it goes right after: a page of the same parent. Empty
    /// for the first place; left out or `null`, the last place.
    pub after: Option<String>,
}

impl NewPage {
    /// Checks the shape of the page as a request sends it.
    ///
    /// # Errors
    ///
    /// Returns the title if it is longer than a block's may be, and the icon if it is
    /// more than one grapheme.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        refuse_title(&mut refused, Some(&self.title));
        refuse_icon(&mut refused, Some(&self.icon));
        refused.into_result()
    }
}

/// Where a page moves to, with every page below it: within its wiki.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PageMove {
    /// The identifier of the page it goes below: a page of the same wiki, neither the
    /// page itself nor one below it. Left out or empty, the page goes to the top of the
    /// wiki.
    pub parent_id: String,
    /// The identifier of the page it goes right after: another page of that parent.
    /// Empty for the first place; left out or `null`, the last place.
    pub after: Option<String>,
}

/// What a copy of a page, with every page below it, is given: its title, for the copy
/// of the page asked for alone (the pages below it keep theirs).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PageDuplicate {
    /// The copy's title (at most 16,383 characters); left out or `null`, the page's own.
    /// A client names the copy in its reader's language (" (copy)"): the server does not.
    #[schema(max_length = 16_383)]
    pub title: Option<String>,
}

impl PageDuplicate {
    /// Refuses, at `title`, a title longer than [`BLOCK_TITLE_MAX_CHARS`] characters.
    ///
    /// # Errors
    ///
    /// Returns the refusal if the title may not be stored.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        refuse_title(&mut refused, self.title.as_deref());
        refused.into_result()
    }
}

/// What a title that is too long is refused with.
const TITLE_TOO_LONG: &str = "the title is longer than 16383 characters";
const _: () = assert!(
    BLOCK_TITLE_MAX_CHARS == 16_383,
    "TITLE_TOO_LONG names the limit"
);

/// What a new body without `readAt` is refused with.
const READ_AT_MISSING: &str =
    "a new body is sent with readAt, the updatedAt of the page as it was read";

/// What a page is changed to. A member that is left out stays as it is. Where the page
/// is in the tree is none of them: a member the patch does not have is refused, so
/// that a request to move the page does not pass for one that did.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct PagePatch {
    /// The new title (at most 16,383 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 16_383)]
    pub title: Option<String>,
    /// The new icon, at most one grapheme; empty for none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The new body; `null` takes the body away. Sent only with `readAt`.
    #[serde(skip_serializing_if = "BodyChange::is_keep")]
    #[schema(value_type = Option<Body>)]
    pub body: BodyChange,
    /// The `updatedAt` of the page as the client read it: if the page has changed since,
    /// the patch is refused with 409 and changes nothing. Needed with `body`, and
    /// checked whenever it is sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
}

impl PagePatch {
    /// Checks the shape of the patch as a request sends it, all of it.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: a title longer than a block's may be, an
    /// icon of more than one grapheme, and a new body without `readAt`.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if !self.body.is_keep() && self.read_at.is_none() {
            refused.refuse("readAt", RefusalReason::Required, READ_AT_MISSING);
        }
        refuse_title(&mut refused, self.title.as_deref());
        refuse_icon(&mut refused, self.icon.as_deref());
        refused.into_result()
    }

    /// The patch of the page's block that does what this patch says.
    #[must_use]
    pub fn into_block_patch(self) -> BlockPatch {
        let mut updated_fields = JsonMap::new();
        if let Some(icon) = self.icon {
            updated_fields.insert(PAGE_ICON_FIELD.to_owned(), Value::from(icon));
        }
        BlockPatch {
            title: self.title,
            updated_fields,
            body: self.body,
            read_at: self.read_at,
            ..BlockPatch::default()
        }
    }
}

/// Refuses a title longer than a block's may be ([`BLOCK_TITLE_MAX_CHARS`]), where a
/// request sends one: named here, which the refusal of the block that is stored does
/// not do.
pub(crate) fn refuse_title(refused: &mut Refusals, title: Option<&str>) {
    if title.is_some_and(|title| title.chars().count() > BLOCK_TITLE_MAX_CHARS) {
        refused.refuse("title", RefusalReason::TooLong, TITLE_TOO_LONG);
    }
}

/// Refuses an icon of more than one grapheme.
fn refuse_icon(refused: &mut Refusals, icon: Option<&str>) {
    if icon.is_some_and(|icon| !is_icon(icon)) {
        refused.refuse("icon", RefusalReason::Invalid, ICON_OF_SEVERAL);
    }
}

#[cfg(test)]
mod tests;

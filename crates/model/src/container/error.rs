//! Reasons a [`Container`](super::Container), or a change of one, is rejected before it
//! is stored.

use thiserror::Error;

use super::ContainerKind;
use crate::card_property::CardPropertyError;

/// Reasons a [`Container`](super::Container), or a change of one, is rejected before it
/// is stored.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ContainerError {
    /// The board names no workspace.
    #[error("empty-workspace-id")]
    EmptyWorkspaceId,
    /// A card property definition of the board is malformed.
    #[error(transparent)]
    InvalidCardProperty(#[from] CardPropertyError),
    /// A member of the board holds U+0000, which PostgreSQL cannot store in text or
    /// `jsonb`.
    #[error("the {member} of the board holds the character U+0000")]
    NulCharacter {
        /// The member, as the API names it.
        member: &'static str,
    },
    /// A text member of the board exceeds its character limit.
    #[error("the {member} of the board is at most {limit} characters")]
    TooLong {
        /// The member, as the API names it.
        member: &'static str,
        /// The maximum allowed length in characters.
        limit: usize,
    },
    /// A new order of the card properties names a property twice.
    #[error("the order names each property of the board once: {id:?} is named twice")]
    PropertyNamedTwice {
        /// The property's identifier.
        id: String,
    },
    /// A new order of the card properties names a property the board does not have.
    #[error("the order names the properties of the board: it has no {id:?}")]
    PropertyUnknown {
        /// The identifier the order named.
        id: String,
    },
    /// A new order of the card properties leaves some of the board's properties out.
    #[error("the order names every property of the board: {named} of its {total} are named")]
    PropertiesLeftOut {
        /// How many the order names.
        named: usize,
        /// How many the board has.
        total: usize,
    },
    /// The board is stored as of another kind than it was made as.
    #[error("a {stored} does not become a {asked}: the kind of a board never changes")]
    KindChanges {
        /// The kind it is.
        stored: ContainerKind,
        /// The kind it was to become.
        asked: ContainerKind,
    },
    /// A wiki is stored as a template.
    #[error("a wiki is no template")]
    WikiIsTemplate,
    /// A wiki is stored with card properties.
    #[error("a wiki has no card properties: it holds pages and no cards")]
    WikiHasCardProperties,
    /// A diary is stored as a template.
    #[error("a diary is no template")]
    DiaryIsTemplate,
    /// A diary is stored with card properties.
    #[error("a diary has no card properties: it holds entries and no cards")]
    DiaryHasCardProperties,
    /// A diary is stored as open: there is nobody to open it to.
    #[error("a diary is private: its visibility is `private`")]
    DiaryNotPrivate,
    /// A diary is stored in a workspace that is not of a user's own space.
    #[error("a diary is of a user's own space: no other workspace has one")]
    DiaryOffOwnSpace,
    /// The space would have more diaries than it may, those in the trash not counted.
    #[error("the space would have more than {limit} diaries")]
    TooManyDiaries {
        /// The most diaries a space may have.
        limit: u32,
    },
    /// A course is stored with card properties.
    #[error("a course has no card properties: it holds units and no cards")]
    CourseHasCardProperties,
    /// A trip is stored as a template.
    #[error("a trip is no template")]
    TripIsTemplate,
    /// A trip is stored with card properties.
    #[error("a trip has no card properties: it holds travel plans and no cards")]
    TripHasCardProperties,
    /// A journal is stored as a template.
    #[error("a journal is no template")]
    JournalIsTemplate,
    /// A journal is stored with card properties.
    #[error("a journal has no card properties: it holds journal entries and no cards")]
    JournalHasCardProperties,
    /// `dueDatePropertyId` names no `date` card property of the board.
    #[error("dueDatePropertyId must name a date property of the board")]
    InvalidDueDateProperty,
    /// `doneWhen` names no `select`, `multiSelect` or `checkbox` property, or names an
    /// option not belonging to that property.
    #[error("doneWhen must name a select, multiSelect or checkbox property and its options")]
    InvalidDoneWhen,
    /// `cardIdPrefix` is set on a non-board container or does not match `^[A-Z][A-Z0-9]{1,7}$`.
    #[error("cardIdPrefix must match ^[A-Z][A-Z0-9]{{1,7}}$ on a board")]
    InvalidCardIdPrefix,
}

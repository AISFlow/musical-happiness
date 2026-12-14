//! What the model refuses of a block, a board, a relation or a card a client sent, as the
//! problems the API answers with.

use fvoci_model::{
    AuthParamError, BlockError, CardError, CardPropertyError, CategoryError, ContainerError,
    RELATION_LIMIT, Refusal, RefusalReason, Refusals, RelationError, RelationProblem,
    SubscriptionError,
};

use fvoci_store::StoreError;

use super::{AppError, MAX_ENTRIES, Place, Reason, Refused, Subject};

impl From<ContainerError> for AppError {
    fn from(refused: ContainerError) -> Self {
        Self::from_container_error(refused)
    }
}

impl AppError {
    /// Collapses every body refusal at `from` or below it directly onto `to`: for a
    /// request that carries a single scalar/value member (such as `CardMovesRequest`'s
    /// `/groupValue`) instead of a keyed map under `/fields/<id>`.
    #[must_use]
    pub fn collapsed(mut self, from: &str, to: &str) -> Self {
        for refused in &mut self.refused {
            let Place::Body(pointer) = &mut refused.place else {
                continue;
            };
            if pointer == from
                || pointer
                    .strip_prefix(from)
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                to.clone_into(pointer);
            }
        }
        self
    }

    /// Maps a [`ContainerError`] refused by the store into an HTTP error.
    pub(super) fn from_container_error(refused: ContainerError) -> Self {
        match refused {
            ContainerError::InvalidCardProperty(_)
            | ContainerError::PropertyNamedTwice { .. }
            | ContainerError::PropertyUnknown { .. }
            | ContainerError::PropertiesLeftOut { .. } => Self::refused_card_properties(refused),
            ContainerError::TooLong { member, limit } => {
                let mut refused_list = Refusals::new();
                refused_list.refuse(member, RefusalReason::TooLong, refused.to_string());
                let mut error =
                    Self::from(refused_list).with_limit(u64::try_from(limit).unwrap_or(u64::MAX));
                error.subject = Some(Subject::Board);
                error
            }
            ContainerError::InvalidDueDateProperty
            | ContainerError::InvalidDoneWhen
            | ContainerError::InvalidCardIdPrefix
            | ContainerError::NulCharacter { .. } => {
                let field = match &refused {
                    ContainerError::InvalidCardIdPrefix => "cardIdPrefix",
                    ContainerError::NulCharacter { member } => member,
                    _ => "properties",
                };
                let mut error =
                    Self::bad_request(StoreError::InvalidContainer(refused)).with_field(field);
                error.subject = Some(Subject::Board);
                error
            }
            ContainerError::KindChanges { .. }
            | ContainerError::WikiIsTemplate
            | ContainerError::WikiHasCardProperties
            | ContainerError::DiaryIsTemplate
            | ContainerError::DiaryHasCardProperties
            | ContainerError::DiaryNotPrivate
            | ContainerError::DiaryOffOwnSpace
            | ContainerError::TooManyDiaries { .. }
            | ContainerError::JournalIsTemplate
            | ContainerError::JournalHasCardProperties
            | ContainerError::CourseHasCardProperties
            | ContainerError::TripIsTemplate
            | ContainerError::TripHasCardProperties => Self::not_of_its_kind(refused),
            ContainerError::EmptyWorkspaceId => {
                Self::from(anyhow::Error::from(StoreError::InvalidContainer(refused)))
            }
        }
    }
}

impl From<BlockError> for AppError {
    fn from(error: BlockError) -> Self {
        match error {
            BlockError::TitleSizeLimitExceeded | BlockError::FieldsSizeLimitExceeded => {
                Self::bad_request(error)
            }
            BlockError::InvalidCardProperties(property_error) => {
                Self::from_card_property_value_error(&property_error)
            }
            BlockError::BodyNotAllowed
            | BlockError::BodyFileNotOfContainer
            | BlockError::FileBlockInComment
            | BlockError::TransclusionInComment
            | BlockError::SyncedBlockInComment
            | BlockError::ActionButtonInComment
            | BlockError::BoardViewNotAllowed
            | BlockError::EmbedNotAllowed
            | BlockError::BodyTooLarge => Self::bad_request(error).with_field("body"),
            BlockError::NulInTitle | BlockError::AttachmentTitleNotAName => {
                Self::bad_request(error).with_field("title")
            }
            BlockError::InvalidCardField { .. }
            | BlockError::InvalidViewField { .. }
            | BlockError::InvalidPageField { .. }
            | BlockError::InvalidEntryField { .. }
            | BlockError::InvalidJournalEntryField { .. }
            | BlockError::InvalidUnitField { .. }
            | BlockError::EntryDateChanges
            | BlockError::NulInFields
            | BlockError::TemplateCardHasChildren => Self::bad_request(error).with_field("fields"),
            BlockError::DayTaken { .. } => Self::conflict(error).with_reason(Reason::DayTaken),
            BlockError::TooManyEntries { limit } | BlockError::TooManyJournalEntries { limit } => {
                Self::bad_request(error)
                    .with_reason(Reason::TooManyEntries)
                    .with_limit(u64::from(limit))
            }
            BlockError::TooManyUnits { limit } => Self::bad_request(error)
                .with_reason(Reason::TooManyUnits)
                .with_limit(u64::from(limit)),
            BlockError::TooManyChapters { limit } => Self::bad_request(error)
                .with_reason(Reason::TooManyChapters)
                .with_limit(u64::from(limit)),
            BlockError::TooManyCards { limit } => Self::bad_request(error)
                .with_reason(Reason::TooManyCards)
                .with_limit(u64::from(limit)),
            BlockError::AfterNotSibling => Self::bad_request(error).with_field("after"),
            BlockError::PageTooDeep { limit } => Self::bad_request(error)
                .with_reason(Reason::PageTooDeep)
                .with_limit(u64::from(limit))
                .with_field("parentId"),
            BlockError::CardTooDeep { limit } => Self::bad_request(error)
                .with_reason(Reason::CardTooDeep)
                .with_limit(u64::from(limit))
                .with_field("parentId"),
            BlockError::RecurrenceNeedsBoardRules => Self::bad_request(error)
                .with_reason(Reason::RecurrenceNeedsBoardRules)
                .with_field("recurrence"),
            BlockError::TooManyPages { limit } => Self::bad_request(error)
                .with_reason(Reason::TooManyPages)
                .with_limit(u64::from(limit)),
            BlockError::InvalidRelation(error) => Self::from(error),
            BlockError::TypeNotCurrent
            | BlockError::TypeChanges
            | BlockError::PageByBlocks
            | BlockError::PageOffWiki
            | BlockError::NotPageOnWiki
            | BlockError::EntryByBlocks
            | BlockError::EntryOffDiary
            | BlockError::NotEntryOnDiary
            | BlockError::JournalEntryByBlocks
            | BlockError::JournalEntryOffJournal
            | BlockError::NotJournalEntryOnJournal
            | BlockError::UnitByBlocks
            | BlockError::UnitOffCourse
            | BlockError::NotUnitOnCourse
            | BlockError::NotNoteOnTrip => Self::bad_request(error).with_field("type"),
            BlockError::InvalidNoteField { field, .. } => {
                Self::bad_request(error).with_field(field)
            }
            BlockError::ParentNotOnContainer
            | BlockError::ParentBelowBlock
            | BlockError::CommentNotOnCardOrPage
            | BlockError::ParentIsComment
            | BlockError::ViewBelowBlock
            | BlockError::ParentIsView
            | BlockError::AttachmentNotOnCard
            | BlockError::ParentIsAttachment
            | BlockError::PageNotBelowPage
            | BlockError::EntryBelowBlock
            | BlockError::JournalEntryBelowBlock
            | BlockError::NoteBelowBlock
            | BlockError::UnitParentNotChapter
            | BlockError::ChapterBelowBlock
            | BlockError::CardNotBelowCard
            | BlockError::CardBelowTemplate
            | BlockError::TemplateCardBelowBlock => Self::bad_request(error).with_field("parentId"),
            BlockError::EmptyContainerId => Self::from(anyhow::Error::from(error)),
        }
    }
}

impl From<RelationError> for AppError {
    /// A bad request on `fields` (where a card's property values are), with the reason
    /// of the problem: the words name the property, and no card.
    fn from(error: RelationError) -> Self {
        let reason = match error.problem {
            RelationProblem::NotAList => Reason::RelationNotAList,
            RelationProblem::ToItself => Reason::RelationToItself,
            RelationProblem::Repeated => Reason::RelationRepeated,
            RelationProblem::TooMany => Reason::RelationTooMany,
            RelationProblem::NotACard => Reason::RelationNotACard,
            RelationProblem::CardNotFound => Reason::RelationCardNotFound,
            RelationProblem::Cycle => Reason::RelationCycle,
        };
        let refused = Self::bad_request(&error).with_reason(reason);
        let refused = if error.problem == RelationProblem::TooMany {
            refused.with_limit(u64::try_from(RELATION_LIMIT).unwrap_or(u64::MAX))
        } else {
            refused
        };
        refused.with_field("fields")
    }
}

impl From<CardError> for AppError {
    fn from(error: CardError) -> Self {
        match error {
            // What a client sent.
            CardError::BoardIdMismatch | CardError::Invalid(_) => Self::bad_request(error),
            CardError::ReadAtMissing => Self::bad_request(error).with_field("readAt"),
            // What is stored cannot be read as a card.
            CardError::NotCardBlock | CardError::InvalidFieldType { .. } => {
                Self::from(anyhow::Error::from(error))
            }
        }
    }
}

impl AppError {
    /// A bad request for what a board of its kind is not, at the member of the board
    /// that says otherwise: a template or card properties of a wiki or a diary, a diary
    /// that is not private, and any other at its kind. One diary more than a space has
    /// is refused with its reason and the limit, at no member.
    pub(super) fn not_of_its_kind(refused: ContainerError) -> Self {
        if let ContainerError::TooManyDiaries { limit } = refused {
            return Self::bad_request(refused)
                .with_reason(Reason::TooManyDiaries)
                .with_limit(u64::from(limit));
        }
        let member = match refused {
            ContainerError::WikiIsTemplate
            | ContainerError::DiaryIsTemplate
            | ContainerError::TripIsTemplate
            | ContainerError::JournalIsTemplate => "isTemplate",
            ContainerError::WikiHasCardProperties
            | ContainerError::DiaryHasCardProperties
            | ContainerError::CourseHasCardProperties
            | ContainerError::TripHasCardProperties
            | ContainerError::JournalHasCardProperties => "cardProperties",
            ContainerError::DiaryNotPrivate => "type",
            _ => "kind",
        };
        let mut error = Self::bad_request(refused).with_field(member);
        error.subject = Some(Subject::Board);
        error
    }
}

impl From<AuthParamError> for AppError {
    fn from(error: AuthParamError) -> Self {
        Self::from(Refusals::from(Refusal::from(error)))
    }
}

impl From<CategoryError> for AppError {
    fn from(error: CategoryError) -> Self {
        Self::from(error.into_refusals())
    }
}

impl From<SubscriptionError> for AppError {
    fn from(error: SubscriptionError) -> Self {
        Self::from(error.into_refusals())
    }
}

impl From<Refusals> for AppError {
    /// A bad request that lists every member the check refused, each with its place and
    /// cause.
    fn from(refusals: Refusals) -> Self {
        let mut error = if refusals.len() > MAX_ENTRIES {
            Self::bad_request(format_args!(
                "{refusals}; the first {MAX_ENTRIES} are listed"
            ))
        } else {
            Self::bad_request(&refusals)
        };
        error.refused = refusals
            .into_iter()
            .take(MAX_ENTRIES)
            .map(|refusal| Refused {
                place: Place::Body(refusal.pointer),
                reason: Some(refusal.reason.as_str()),
            })
            .collect();
        error
    }
}

impl AppError {
    /// A card's property values refused by the model or store (400), pointing at
    /// `/fields/<id>` (moved to `/properties/<id>`, `/updatedProperties/<id>`, or
    /// collapsed to `/groupValue` by card routes) with a typed `reason` and no echoed
    /// property ID in prose.
    fn from_card_property_value_error(error: &CardPropertyError) -> Self {
        let mut refused = Refusals::new();
        let detail = error.to_string();
        match error {
            CardPropertyError::InvalidValue { id }
            | CardPropertyError::InvalidDateValue { id, .. }
            | CardPropertyError::InvalidRelationLink { id, .. }
            | CardPropertyError::NotADateValue { id }
            | CardPropertyError::DateValueOfOtherProperty { id }
            | CardPropertyError::RelationValueOfOtherProperty { id }
            | CardPropertyError::ComputedValue { id }
            | CardPropertyError::InvalidTypedValue { id, .. } => {
                refused.refuse_within("fields", id, RefusalReason::Invalid, detail);
            }
            _ => refused.refuse("fields", RefusalReason::Invalid, detail),
        }
        Self::from(refused)
    }

    /// A board's card properties the model refuses (400), with the reason of a refused
    /// formula, rollup or circle of computed properties.
    pub(super) fn refused_card_properties(refused: ContainerError) -> Self {
        if let ContainerError::InvalidCardProperty(CardPropertyError::NameTooLong {
            index,
            limit,
            ..
        }) = &refused
        {
            let limit = u64::try_from(*limit).unwrap_or(u64::MAX);
            let mut refused_list = Refusals::new();
            refused_list.refuse_at(
                format!("/cardProperties/{index}/name"),
                RefusalReason::TooLong,
                refused.to_string(),
            );
            let mut error = Self::from(refused_list).with_limit(limit);
            error.subject = Some(Subject::Board);
            return error;
        }
        if let ContainerError::InvalidCardProperty(CardPropertyError::PairedNameTooLong {
            id,
            limit,
        }) = &refused
        {
            let limit = u64::try_from(*limit).unwrap_or(u64::MAX);
            let mut refused_list = Refusals::new();
            refused_list.refuse_within(
                "pairedPropertyNames",
                id,
                RefusalReason::TooLong,
                refused.to_string(),
            );
            let mut error = Self::from(refused_list).with_limit(limit);
            error.subject = Some(Subject::Board);
            return error;
        }
        if let ContainerError::InvalidCardProperty(CardPropertyError::TooManyComputedProperties {
            limit,
        }) = &refused
        {
            let limit = u64::try_from(*limit).unwrap_or(u64::MAX);
            return Self::bad_request(fvoci_store::StoreError::InvalidContainer(refused))
                .with_reason(Reason::TooManyComputedProperties)
                .with_field("cardProperties")
                .with_limit(limit);
        }
        let reason = match &refused {
            ContainerError::InvalidCardProperty(property) => match property {
                CardPropertyError::InvalidFormula { .. } => Some(Reason::InvalidFormula),
                CardPropertyError::InvalidRollup { .. } => Some(Reason::InvalidRollup),
                CardPropertyError::ComputedCycle { .. } => Some(Reason::ComputedCycle),
                _ => None,
            },
            _ => None,
        };
        let error = Self::bad_request(fvoci_store::StoreError::InvalidContainer(refused));
        match reason {
            Some(reason) => error.with_reason(reason).with_field("cardProperties"),
            None => error,
        }
    }
}

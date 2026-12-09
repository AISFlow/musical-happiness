//! Deserialization wire types for Trello board JSON exports.
//!
//! Uses streaming [`Bounded`] and [`CommentActions`] visitors so an oversized
//! JSON array is rejected immediately at element `N + 1` instead of allocating unbounded
//! vectors before post-parse count checks run.

use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{self, Deserializer, SeqAccess, Visitor};

use super::staged_authors::{
    AuthorCollector, MAX_AUTHOR_KEY_CHARS, MAX_DISPLAY_CHARS, StagedAuthor, StagedAuthors,
};
use super::summary::{BundleLimits, truncate_chars};
use crate::error::{AppError, Reason};

/// Prefix embedded in custom Serde errors when a streaming element ceiling is exceeded,
/// allowing `convert_trello_bytes` to surface `413` (`Reason::ArchiveTooLarge`).
pub(super) const TRELLO_LIMIT_PREFIX: &str = "trello_limit_exceeded:";

/// Hard streaming ceiling on total raw `actions` entries scanned in a Trello export
/// (most of which are non-comment activity records discarded on the fly).
pub(super) const MAX_ACTIONS_CEILING: usize = 100_000;

/// Hard streaming ceiling on board-level `members` entries in a Trello JSON export.
pub(crate) const MAX_TRELLO_MEMBERS: usize = 5_000;

/// Hard streaming ceiling on per-card `idMembers` entries in a Trello JSON export.
pub(crate) const MAX_CARD_MEMBERS: usize = 200;

/// Maximum pre-allocated capacity trusted from a `SeqAccess::size_hint`.
const INITIAL_SEQ_CAP: usize = 256;

/// A vector deserialized with a hard streaming element ceiling `N`.
#[derive(Debug, Clone)]
pub(super) struct Bounded<T, const N: usize>(pub(super) Vec<T>);

impl<T, const N: usize> Default for Bounded<T, N> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T, const N: usize> Deserialize<'de> for Bounded<T, N>
where
    T: Deserialize<'de>,
{
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BoundedVisitor<T, const N: usize>(PhantomData<T>);

        impl<'de, T, const N: usize> Visitor<'de> for BoundedVisitor<T, N>
        where
            T: Deserialize<'de>,
        {
            type Value = Bounded<T, N>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a sequence of at most {N} elements")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let cap = seq.size_hint().unwrap_or(0).min(N).min(INITIAL_SEQ_CAP);
                let mut items = Vec::with_capacity(cap);
                while let Some(item) = seq.next_element()? {
                    if items.len() == N {
                        return Err(de::Error::custom(format!("{TRELLO_LIMIT_PREFIX}{N}")));
                    }
                    items.push(item);
                }
                Ok(Bounded(items))
            }
        }

        deserializer.deserialize_seq(BoundedVisitor(PhantomData))
    }
}

/// Streaming collector for Trello `actions` that retains only `"commentCard"` entries
/// (up to [`BundleLimits::DEFAULT_MAX_TRELLO_COMMENTS`]) and caps total scanned actions
/// at [`MAX_ACTIONS_CEILING`].
#[derive(Debug, Default)]
pub(super) struct CommentActions(pub(super) Vec<TrelloAction>);

impl<'de> Deserialize<'de> for CommentActions {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ActionsVisitor;

        impl<'de> Visitor<'de> for ActionsVisitor {
            type Value = CommentActions;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a sequence of Trello actions")
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut comments = Vec::new();
                let mut seen: usize = 0;
                while let Some(action) = seq.next_element::<TrelloAction>()? {
                    if seen == MAX_ACTIONS_CEILING {
                        return Err(de::Error::custom(format!(
                            "{TRELLO_LIMIT_PREFIX}{MAX_ACTIONS_CEILING}"
                        )));
                    }
                    seen += 1;
                    if action.action_type == "commentCard" {
                        if comments.len() == BundleLimits::DEFAULT_MAX_TRELLO_COMMENTS {
                            return Err(de::Error::custom(format!(
                                "{TRELLO_LIMIT_PREFIX}{}",
                                BundleLimits::DEFAULT_MAX_TRELLO_COMMENTS
                            )));
                        }
                        comments.push(action);
                    }
                }
                Ok(CommentActions(comments))
            }
        }

        deserializer.deserialize_seq(ActionsVisitor)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloBoard {
    pub(super) name: String,
    #[serde(default)]
    pub(super) desc: String,
    pub(super) lists: Option<Bounded<TrelloList, { BundleLimits::DEFAULT_MAX_TRELLO_LISTS }>>,
    pub(super) cards: Option<Bounded<TrelloCard, { BundleLimits::DEFAULT_MAX_TRELLO_CARDS }>>,
    #[serde(default)]
    pub(super) labels: Bounded<TrelloLabel, { BundleLimits::DEFAULT_MAX_TRELLO_LABELS }>,
    #[serde(default)]
    pub(super) checklists:
        Bounded<TrelloChecklist, { BundleLimits::DEFAULT_MAX_TRELLO_CHECKLISTS }>,
    #[serde(default)]
    pub(super) members: Bounded<TrelloMember, MAX_TRELLO_MEMBERS>,
    #[serde(default)]
    pub(super) actions: CommentActions,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloList {
    pub(super) id: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) closed: bool,
    #[serde(default)]
    pub(super) pos: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloLabel {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) color: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloCard {
    pub(super) id: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) desc: String,
    #[serde(default)]
    pub(super) closed: bool,
    #[serde(default)]
    pub(super) id_list: String,
    #[serde(default)]
    pub(super) pos: f64,
    #[serde(default)]
    pub(super) due: Option<String>,
    #[serde(default)]
    pub(super) start: Option<String>,
    #[serde(default)]
    pub(super) id_labels: Bounded<String, { BundleLimits::DEFAULT_MAX_TRELLO_LABELS }>,
    #[serde(default)]
    pub(super) labels: Bounded<TrelloLabel, { BundleLimits::DEFAULT_MAX_TRELLO_LABELS }>,
    #[serde(default)]
    pub(super) id_checklists: Bounded<String, { BundleLimits::DEFAULT_MAX_TRELLO_CHECKLISTS }>,
    #[serde(default)]
    pub(super) id_members: Bounded<String, MAX_CARD_MEMBERS>,
    #[serde(default)]
    pub(super) attachments:
        Bounded<TrelloAttachment, { BundleLimits::DEFAULT_MAX_TRELLO_ATTACHMENTS }>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloChecklist {
    pub(super) id: String,
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) id_card: String,
    #[serde(default)]
    pub(super) pos: f64,
    #[serde(default)]
    pub(super) check_items:
        Bounded<TrelloCheckItem, { BundleLimits::DEFAULT_MAX_TRELLO_CHECK_ITEMS }>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloCheckItem {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) state: String,
    #[serde(default)]
    pub(super) pos: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloAttachment {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloAction {
    #[serde(default, rename = "type")]
    pub(super) action_type: String,
    #[serde(default)]
    pub(super) date: Option<String>,
    #[serde(default)]
    pub(super) data: TrelloActionData,
    #[serde(default)]
    pub(super) member_creator: Option<TrelloMember>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloActionData {
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) card: Option<TrelloActionCard>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloActionCard {
    #[serde(default)]
    pub(super) id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TrelloMember {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) full_name: Option<String>,
    #[serde(default)]
    pub(super) username: Option<String>,
    #[serde(default)]
    pub(super) email: Option<String>,
}

/// Collects exact `block.id`-keyed author attributions and kept attachment counts during
/// Trello board conversion without re-parsing the export.
#[derive(Debug, Default)]
pub(super) struct TrelloAuthorBuilder {
    collector: AuthorCollector,
    key_by_member_id: HashMap<String, (String, String)>,
}

impl TrelloAuthorBuilder {
    pub(super) fn from_members(members: &[TrelloMember]) -> Self {
        let mut builder = Self::default();
        for member in members {
            if let Some(raw) = trello_member_to_author(member) {
                let id = member.id.trim();
                if !id.is_empty() {
                    builder.key_by_member_id.insert(
                        id.to_owned(),
                        (raw.external_key.clone(), raw.display_name.clone()),
                    );
                }
                builder.collector.record_author(raw);
            }
        }
        builder
    }

    pub(super) fn record_card(&mut self, card_id: &str, card: &TrelloCard) {
        let links = card
            .attachments
            .0
            .iter()
            .filter(|att| !att.url.trim().is_empty() || !att.name.trim().is_empty())
            .count();
        self.collector.add_external_attachments(links);
        let pairs: Vec<(String, String)> = card
            .id_members
            .0
            .iter()
            .filter_map(|mid| self.key_by_member_id.get(mid.trim()).cloned())
            .collect();
        if !pairs.is_empty() {
            self.collector.record_block_pairs(card_id, pairs);
        }
    }

    pub(super) fn record_comment(&mut self, comment_id: &str, creator: Option<&TrelloMember>) {
        if let Some(raw) = creator.and_then(trello_member_to_author) {
            self.collector.record_block(comment_id, [raw]);
        }
    }

    pub(super) fn finish(self) -> StagedAuthors {
        self.collector.finish()
    }
}

fn trello_member_to_author(member: &TrelloMember) -> Option<StagedAuthor> {
    let display = member
        .full_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            member
                .username
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;
    let raw_key = if !member.id.trim().is_empty() {
        format!("trello:{}", member.id.trim())
    } else if let Some(u) = member
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!("trello:{u}")
    } else {
        format!("trello:{display}")
    };
    let email = member
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| s.contains('@'))
        .map(|s| truncate_chars(s, MAX_DISPLAY_CHARS));
    Some(StagedAuthor {
        external_key: truncate_chars(&raw_key, MAX_AUTHOR_KEY_CHARS),
        display_name: truncate_chars(display, MAX_DISPLAY_CHARS),
        email,
    })
}

pub(super) fn check_trello_counts(
    lists: &[TrelloList],
    labels: &[TrelloLabel],
    cards: &[TrelloCard],
    checklists: &[TrelloChecklist],
    actions: &[TrelloAction],
    limits: &BundleLimits,
) -> Result<(), AppError> {
    if lists.len() > limits.max_trello_lists {
        return Err(too_many("Trello lists", limits.max_trello_lists));
    }
    if labels.len() > limits.max_trello_labels {
        return Err(too_many("Trello labels", limits.max_trello_labels));
    }
    if cards.len() > limits.max_trello_cards {
        return Err(too_many("Trello cards", limits.max_trello_cards));
    }
    if checklists.len() > limits.max_trello_checklists {
        return Err(too_many("Trello checklists", limits.max_trello_checklists));
    }
    let check_items: usize = checklists.iter().fold(0_usize, |acc, list| {
        acc.saturating_add(list.check_items.0.len())
    });
    if check_items > limits.max_trello_check_items {
        return Err(too_many(
            "Trello checklist items",
            limits.max_trello_check_items,
        ));
    }
    let attachments: usize = cards.iter().fold(0_usize, |acc, card| {
        acc.saturating_add(card.attachments.0.len())
    });
    if attachments > limits.max_trello_attachments {
        return Err(too_many(
            "Trello attachments",
            limits.max_trello_attachments,
        ));
    }
    let comments = actions
        .iter()
        .filter(|action| action.action_type == "commentCard")
        .count();
    if comments > limits.max_trello_comments {
        return Err(too_many("Trello comments", limits.max_trello_comments));
    }
    Ok(())
}

pub(super) fn too_many(what: &str, limit: usize) -> AppError {
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    AppError::too_large(
        format_args!("Trello export has more than {limit} {what}"),
        limit_u64,
    )
    .with_reason(Reason::ArchiveTooLarge)
}

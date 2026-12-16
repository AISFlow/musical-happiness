//! A rule as its board's admins read it, what a change of it sends, what its runs left in
//! its log, and what a dry run answers.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{AutomationAction, AutomationCondition, AutomationSettings, AutomationTrigger};
use crate::{JsonMap, PropertyValue};

/// Why a rule that is on does not run: it waits for an admin to save it or turn it on
/// again, which makes them its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutomationPause {
    /// Its owner may no longer manage the board's automations, or their account is gone.
    OwnerLostAccess,
    /// A property, an option or a person it names is gone from the board.
    StaleSettings,
}

impl AutomationPause {
    /// The word of the pause, as the API and the database write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwnerLostAccess => "ownerLostAccess",
            Self::StaleSettings => "staleSettings",
        }
    }

    /// Every pause, in the order of their declaration.
    pub const ALL: [Self; 2] = [Self::OwnerLostAccess, Self::StaleSettings];
}

/// The error of reading a word that names none of an automation's closed sets: the
/// word.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no word of this closed set of an automation")]
pub struct ParseAutomationWordError(pub String);

/// The member of `all` whose word is `word`.
fn of_word<T: Copy>(
    all: &[T],
    word: &str,
    as_str: impl Fn(T) -> &'static str,
) -> Result<T, ParseAutomationWordError> {
    all.iter()
        .copied()
        .find(|member| as_str(*member) == word)
        .ok_or_else(|| ParseAutomationWordError(word.to_owned()))
}

impl FromStr for AutomationPause {
    type Err = ParseAutomationWordError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        of_word(&Self::ALL, word, Self::as_str)
    }
}

/// A rule as the admins of its board read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Automation {
    /// The rule's identifier.
    pub id: String,
    /// The board it runs on.
    pub board_id: String,
    /// What the admins set.
    #[serde(flatten)]
    pub settings: AutomationSettings,
    /// The admin whose rights the rule runs with: whoever last saved it or turned it
    /// on; empty once their account is gone.
    pub owner_id: String,
    /// Why it does not run while it is on; left out while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<AutomationPause>,
    /// Who made it; empty once their account is gone.
    pub created_by: String,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last saved, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// A change of a rule's [`AutomationSettings`]: each member that is sent replaces what
/// the rule had.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutomationPatch {
    /// The new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 1, max_length = 100)]
    pub name: Option<String>,
    /// Whether it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The new trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<AutomationTrigger>,
    /// The new conditions, all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(max_items = 10)]
    pub conditions: Option<Vec<AutomationCondition>>,
    /// The new actions, all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(min_items = 1, max_items = 10)]
    pub actions: Option<Vec<AutomationAction>>,
    /// The new time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub time_zone: Option<crate::TimeZone>,
}

/// One thing a rule did to a card, or would do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AutomationEffect {
    /// A property took a value (`null`: none).
    #[serde(rename_all = "camelCase")]
    Set {
        /// The property.
        property_id: String,
        /// The value it had.
        #[schema(value_type = Value)]
        before: PropertyValue,
        /// The value it took.
        #[schema(value_type = Value)]
        after: PropertyValue,
    },
    /// A comment was written.
    #[serde(rename_all = "camelCase")]
    Commented {
        /// What it says.
        text: String,
    },
    /// People were told: those the rule names who read the board and did not switch
    /// off what rules tell them, whom the server tells (it says nothing of a rule that
    /// told nobody).
    #[serde(rename_all = "camelCase")]
    Notified {
        /// Who.
        user_ids: Vec<String>,
    },
}

/// How a run of a rule ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutomationRunOutcome {
    /// It did what its effects say.
    Applied,
    /// It did nothing: the card's actions were spent by the rules before it
    /// ([`super::AUTOMATION_ACTIONS_PER_CARD`]), or it would have completed a card
    /// that repeats, which only a person does.
    Skipped,
    /// It did nothing and paused ([`AutomationPause`]).
    Paused,
}

impl AutomationRunOutcome {
    /// The word of the outcome, as the API and the database write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Skipped => "skipped",
            Self::Paused => "paused",
        }
    }

    /// Every outcome, in the order of their declaration.
    pub const ALL: [Self; 3] = [Self::Applied, Self::Skipped, Self::Paused];
}

impl FromStr for AutomationRunOutcome {
    type Err = ParseAutomationWordError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        of_word(&Self::ALL, word, Self::as_str)
    }
}

/// Why a run of a rule did nothing: one of a closed set, which the reader's language
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum AutomationRunReason {
    /// Its owner may no longer manage the automations of the board: it paused.
    OwnerLostAccess,
    /// A property, an option or a person it names is gone from the board: it paused.
    StaleSettings,
    /// The actions the write may run on the card were spent by the rules before it
    /// ([`super::AUTOMATION_ACTIONS_PER_CARD`]): it was skipped.
    ActionCap,
    /// It would complete a card that repeats, which only a person does: it was skipped.
    CompletesRepeating,
    /// The card would not take what it writes (the card would be too large, as a write of
    /// it checks): it was skipped, and the write that fired it stands.
    CardRefused,
    /// What the rules wrote on the card when its deadline was reached was refused (by a
    /// check of the database): the deadline is taken, and not tried again.
    WriteFailed,
}

impl AutomationRunReason {
    /// Every reason, in the order of their declaration.
    pub const ALL: [Self; 6] = [
        Self::OwnerLostAccess,
        Self::StaleSettings,
        Self::ActionCap,
        Self::CompletesRepeating,
        Self::CardRefused,
        Self::WriteFailed,
    ];

    /// The word of the reason, as the API and the database write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwnerLostAccess => "ownerLostAccess",
            Self::StaleSettings => "staleSettings",
            Self::ActionCap => "actionCap",
            Self::CompletesRepeating => "completesRepeating",
            Self::CardRefused => "cardRefused",
            Self::WriteFailed => "writeFailed",
        }
    }
}

impl From<AutomationPause> for AutomationRunReason {
    /// What a run that paused the rule says of why.
    fn from(pause: AutomationPause) -> Self {
        match pause {
            AutomationPause::OwnerLostAccess => Self::OwnerLostAccess,
            AutomationPause::StaleSettings => Self::StaleSettings,
        }
    }
}

impl FromStr for AutomationRunReason {
    type Err = ParseAutomationWordError;

    fn from_str(word: &str) -> Result<Self, Self::Err> {
        of_word(&Self::ALL, word, Self::as_str)
    }
}

/// One run of a rule, as its log keeps it ([`super::AUTOMATION_RUNS_KEPT`] a rule).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRun {
    /// The run's identifier.
    pub id: String,
    /// The rule.
    pub automation_id: String,
    /// The card it ran on.
    pub card_id: String,
    /// How it ended.
    pub outcome: AutomationRunOutcome,
    /// Why it was skipped or paused; left out where it applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<AutomationRunReason>,
    /// What it did.
    pub effects: Vec<AutomationEffect>,
    /// When it ran, in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// A dry run: which rules of the board a write of a card would fire, and what they
/// would do, as the card is now. Nothing is written.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutomationDryRunRequest {
    /// The card, of the board.
    pub card_id: String,
    /// The values a write would set (`null` takes one away). Left out, every rule is
    /// asked as if what fires it had happened to the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub properties: Option<JsonMap>,
}

/// Whether a rule would run, in a dry run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum DryRunVerdict {
    /// It would run, and do what its effects say.
    Fires,
    /// It is off.
    Disabled,
    /// It is paused, or would pause now.
    Paused,
    /// What fires it would not happen.
    NotTriggered,
    /// A condition does not hold.
    ConditionsUnmet,
    /// The actions of the card would be spent by the rules before it.
    ActionCap,
    /// It would complete a card that repeats, which only a person does.
    CompletesRepeating,
    /// The card would not take what it writes.
    CardRefused,
}

/// What a dry run says of one rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DryRunRule {
    /// The rule.
    pub automation_id: String,
    /// Its name.
    pub name: String,
    /// Whether it would run.
    pub verdict: DryRunVerdict,
    /// What it would do; none unless it fires.
    pub effects: Vec<AutomationEffect>,
}

/// What a dry run answers: each rule of the board, in the order they run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AutomationDryRun {
    /// The card.
    pub card_id: String,
    /// The rules.
    pub rules: Vec<DryRunRule>,
}

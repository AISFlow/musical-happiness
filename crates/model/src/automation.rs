//! Board automations: rules a board's admins set that the server runs on every write of
//! one of its cards, in the transaction of that write.
//!
//! A rule is "when this happens to a card ([`AutomationTrigger`]), if the card is so
//! ([`AutomationCondition`], all of them), then do this ([`AutomationAction`], in
//! order)". Every part is one of a closed set, checked against the board's properties
//! when it is saved ([`AutomationSettings::check`]) and again when it runs: a rule whose
//! property, option or person is gone since pauses rather than failing the write.
//!
//! What a rule does is planned without the database ([`plan`]): the same plan is
//! written when a write fires the rule and shown by a dry run, which writes nothing.
//! What a rule writes never fires a rule again: an automation acts once a write.

use serde::{Deserialize, Serialize};

use crate::JsonMap;

mod check;
mod planner;
mod wire;

pub use planner::{AutomationEvent, AutomationPlan, PlanRefusal, plan};
pub use wire::{
    Automation, AutomationDryRun, AutomationDryRunRequest, AutomationEffect, AutomationPatch,
    AutomationPause, AutomationRun, AutomationRunOutcome, AutomationRunReason, DryRunRule,
    DryRunVerdict, ParseAutomationWordError,
};

/// The most rules a board has, on or off.
pub const AUTOMATIONS_PER_BOARD: usize = 50;

/// The most conditions of a rule.
pub const AUTOMATION_CONDITIONS_MAX: usize = 10;

/// The most actions of a rule.
pub const AUTOMATION_ACTIONS_MAX: usize = 10;

/// The most actions one write runs, of all the rules it fires together, in their
/// order: the rules past it are skipped and their runs say so.
pub const AUTOMATION_ACTIONS_PER_WRITE: usize = 25;

/// The most characters of a rule's name.
pub const AUTOMATION_NAME_MAX_CHARS: usize = 100;

/// The most characters of a comment a rule writes, and of a value it sets or compares.
pub const AUTOMATION_TEXT_MAX_CHARS: usize = 2000;

/// The most people one action tells.
pub const AUTOMATION_NOTIFY_MAX: usize = 20;

/// The most days `today+N` (or `today-N`) reaches.
pub const AUTOMATION_DAYS_MAX: i32 = 3650;

/// How many runs a rule keeps in its log, the newest.
pub const AUTOMATION_RUNS_KEPT: i64 = 100;

// The limits below are also said in the schema of the contract (`#[schema(...)]` on
// the members they bound), which takes numbers alone: `tests.rs` holds the two equal.

/// What happened to a card that fires a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum AutomationTrigger {
    /// The card was made: by anybody, or only through one of the board's intake forms.
    #[serde(rename_all = "camelCase")]
    CardCreated {
        /// Where the card came from. Left out, from anywhere.
        #[serde(default)]
        from: CreatedFrom,
    },
    /// The value of a property changed: to anything, or to `to` (an option of a
    /// `select` or one newly among a `multiSelect`'s, `"true"` or `"false"` of a
    /// `checkbox`, the very text of a text).
    #[serde(rename_all = "camelCase")]
    PropertyChanged {
        /// The property.
        property_id: String,
        /// The value it changed to; left out, any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(max_length = 2000)]
        to: Option<String>,
    },
    /// Somebody was given the card: a person property took a user it did not hold.
    #[serde(rename_all = "camelCase")]
    Assigned {
        /// The person property; left out, any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        property_id: Option<String>,
    },
    /// Somebody was taken off the card: a person property let go of a user.
    #[serde(rename_all = "camelCase")]
    Unassigned {
        /// The person property; left out, any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        property_id: Option<String>,
    },
    /// The card's due date (the board's date property of deadlines) was reached: its
    /// day began in the rule's time zone, or its time came. Found by the server's sweep
    /// of deadlines, at most a quarter of an hour late, for deadlines of the last two
    /// days; a card that is done is not swept.
    DueReached,
    /// Somebody commented on the card.
    CommentAdded,
}

/// Where a card that fires [`AutomationTrigger::CardCreated`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum CreatedFrom {
    /// Anywhere: a person, an agent, or an intake form.
    #[default]
    Anywhere,
    /// One of the board's intake forms.
    Form,
}

/// What a card must be for a rule to act on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum AutomationCondition {
    /// The value of a property is `value`: an option of a `select` (or one among a
    /// `multiSelect`'s), `"true"` or `"false"` of a `checkbox`, the very text of a text.
    #[serde(rename_all = "camelCase")]
    PropertyEquals {
        /// The property.
        property_id: String,
        /// The value.
        #[schema(max_length = 2000)]
        value: String,
    },
    /// The property has no value.
    #[serde(rename_all = "camelCase")]
    PropertyEmpty {
        /// The property.
        property_id: String,
    },
    /// The property has a value.
    #[serde(rename_all = "camelCase")]
    PropertyNotEmpty {
        /// The property.
        property_id: String,
    },
    /// The card is given to the user: a person property holds them.
    #[serde(rename_all = "camelCase")]
    AssigneeIncludes {
        /// The person property; left out, any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        property_id: Option<String>,
        /// The user.
        user_id: String,
    },
    /// The card is at the top of its board, below no other card.
    IsTopLevel,
    /// The card is below another card.
    IsChild,
}

/// What a rule does to the card, in its order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum AutomationAction {
    /// Sets the value of a property.
    #[serde(rename_all = "camelCase")]
    SetProperty {
        /// The property: of a text, a number, a `checkbox`, a `select`, a `multiSelect`
        /// or a date.
        property_id: String,
        /// The value.
        value: AutomationValue,
    },
    /// Takes the value of a property away.
    #[serde(rename_all = "camelCase")]
    ClearProperty {
        /// The property: one a person may set.
        property_id: String,
    },
    /// Gives the card to a user: a person property takes them (a `person` property in
    /// place of whom it held).
    #[serde(rename_all = "camelCase")]
    AddAssignee {
        /// The person property.
        property_id: String,
        /// The user, a person of the board's workspace.
        user_id: String,
    },
    /// Takes the card from a user: a person property lets go of them.
    #[serde(rename_all = "camelCase")]
    RemoveAssignee {
        /// The person property.
        property_id: String,
        /// The user.
        user_id: String,
    },
    /// Writes a comment on the card, signed by the rule and by no person.
    #[serde(rename_all = "camelCase")]
    AddComment {
        /// What the comment says, as plain text.
        #[schema(min_length = 1, max_length = 2000)]
        text: String,
    },
    /// Tells people of the card, in their notifications: the users named and, with
    /// `assignees`, everybody the card is given to.
    #[serde(rename_all = "camelCase")]
    NotifyUsers {
        /// The users.
        #[serde(default)]
        #[schema(max_items = 20)]
        user_ids: Vec<String>,
        /// Whether the card's assignees are told too.
        #[serde(default)]
        assignees: bool,
    },
    /// Moves the card to another column of the board: the option of a `select`
    /// property its views group by. The card stays on its board.
    #[serde(rename_all = "camelCase")]
    MoveToColumn {
        /// The `select` property.
        property_id: String,
        /// The option, the column.
        option_id: String,
    },
}

/// A value [`AutomationAction::SetProperty`] sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum AutomationValue {
    /// A text, of a property of text, number, URL, email, phone or `checkbox`
    /// (`"true"` or `"false"`).
    Text {
        /// The text.
        #[schema(max_length = 2000)]
        text: String,
    },
    /// An option of a `select` (in place of the one it had) or of a `multiSelect`
    /// (added to those it has).
    #[serde(rename_all = "camelCase")]
    Option {
        /// The option.
        option_id: String,
    },
    /// The time the rule runs, of a date property.
    Now,
    /// The day the rule runs in its time zone, `days` later (earlier, negative), of a
    /// date property.
    Today {
        /// How many days after today.
        #[serde(default)]
        #[schema(minimum = -3650, maximum = 3650)]
        days: i32,
    },
}

/// What a board's admins set of a rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AutomationSettings {
    /// What the rule is called; not blank.
    #[schema(min_length = 1, max_length = 100)]
    pub name: String,
    /// Whether the rule runs. Left out when it is made, true.
    #[serde(default = "running")]
    pub enabled: bool,
    /// What fires it.
    pub trigger: AutomationTrigger,
    /// What the card must be, all of it. Left out, nothing.
    #[serde(default)]
    #[schema(max_items = 10)]
    pub conditions: Vec<AutomationCondition>,
    /// What it does, in order; at least one.
    #[schema(min_items = 1, max_items = 10)]
    pub actions: Vec<AutomationAction>,
    /// The time zone whose day `today` and a deadline of a day are of: an IANA name,
    /// or `auto` (UTC). Left out, `auto`.
    #[serde(default = "auto_zone")]
    pub time_zone: String,
}

fn running() -> bool {
    true
}

fn auto_zone() -> String {
    crate::TimeZone::AUTO.to_owned()
}

impl AutomationSettings {
    /// The settings with what `patch` sends in place of what they had.
    #[must_use]
    pub fn patched(self, patch: AutomationPatch) -> Self {
        Self {
            name: patch.name.unwrap_or(self.name),
            enabled: patch.enabled.unwrap_or(self.enabled),
            trigger: patch.trigger.unwrap_or(self.trigger),
            conditions: patch.conditions.unwrap_or(self.conditions),
            actions: patch.actions.unwrap_or(self.actions),
            time_zone: patch.time_zone.unwrap_or(self.time_zone),
        }
    }

    /// The users the rule names: whom it gives the card to, tells, or asks the card to
    /// be given to, each once, in the order they are named.
    #[must_use]
    pub fn users_named(&self) -> Vec<&str> {
        let conditions = self
            .conditions
            .iter()
            .flat_map(|condition| match condition {
                AutomationCondition::AssigneeIncludes { user_id, .. } => {
                    std::slice::from_ref(user_id)
                }
                _ => &[],
            });
        let actions = self.actions.iter().flat_map(|action| match action {
            AutomationAction::AddAssignee { user_id, .. }
            | AutomationAction::RemoveAssignee { user_id, .. } => std::slice::from_ref(user_id),
            AutomationAction::NotifyUsers { user_ids, .. } => user_ids.as_slice(),
            _ => &[],
        });
        let mut users: Vec<&str> = Vec::new();
        for user in conditions.chain(actions) {
            if !users.contains(&user.as_str()) {
                users.push(user);
            }
        }
        users
    }

    /// The users the rule gives cards to: those that must still be people of the
    /// board's workspace for it to run.
    #[must_use]
    pub fn users_given_cards(&self) -> Vec<&str> {
        let mut users: Vec<&str> = Vec::new();
        for action in &self.actions {
            if let AutomationAction::AddAssignee { user_id, .. } = action
                && !users.contains(&user_id.as_str())
            {
                users.push(user_id);
            }
        }
        users
    }
}

/// The values of a card's properties, an empty map for a card that has none.
pub(crate) fn values_of(card: &crate::Block) -> &JsonMap {
    static NONE: std::sync::LazyLock<JsonMap> = std::sync::LazyLock::new(JsonMap::new);
    card.card_values().unwrap_or(&NONE)
}

#[cfg(test)]
mod tests;

//! What a board's admins may set of a rule, checked against the board's properties: when
//! the rule is saved, and again each time it runs.

use std::str::FromStr;

use serde_json::Value;

use super::{
    AUTOMATION_ACTIONS_MAX, AUTOMATION_CONDITIONS_MAX, AUTOMATION_DAYS_MAX,
    AUTOMATION_NAME_MAX_CHARS, AUTOMATION_NOTIFY_MAX, AUTOMATION_TEXT_MAX_CHARS, AutomationAction,
    AutomationCondition, AutomationSettings, AutomationTrigger, AutomationValue,
};
use crate::{
    CardPropertyDefinition, Container, JsonMap, PropertyType, RefusalReason, Refusals, TimeZone,
    is_id, validate_card_property_kinds,
};

/// The kinds of property whose values a rule compares or sets as text.
const TEXT_TYPES: [PropertyType; 6] = [
    PropertyType::Text,
    PropertyType::Number,
    PropertyType::Url,
    PropertyType::Email,
    PropertyType::Phone,
    PropertyType::Checkbox,
];

/// The kinds of property whose value the server keeps by itself: a rule reads and sets
/// none of them.
const AUTOMATIC_TYPES: [PropertyType; 4] = [
    PropertyType::CreatedTime,
    PropertyType::CreatedBy,
    PropertyType::UpdatedTime,
    PropertyType::UpdatedBy,
];

/// A check of one rule against one board.
struct Check<'b> {
    definitions: &'b [CardPropertyDefinition],
    refused: Refusals,
}

impl AutomationSettings {
    /// Checks the settings against `board`, the board the rule runs on.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: a name that is blank, too long or holds
    /// U+0000, a time zone that is none, too many conditions, no actions or too many, a
    /// property the board has not or of a kind the part does not take, an option the
    /// property has not, a value that does not fit its property, a user that is no
    /// identifier, a comment that is blank or too long, too many people told or nobody,
    /// and a due date asked of a board that has no date property.
    pub fn check(&self, board: &Container) -> Result<(), Refusals> {
        let mut check = Check {
            definitions: &board.card_properties,
            refused: Refusals::new(),
        };
        check.required("/name", &self.name, AUTOMATION_NAME_MAX_CHARS);
        if TimeZone::from_str(&self.time_zone).is_err() {
            check.refuse("/timeZone", RefusalReason::Invalid, "no time zone");
        }
        check.trigger(&self.trigger, board);
        if self.conditions.len() > AUTOMATION_CONDITIONS_MAX {
            check.refuse(
                "/conditions",
                RefusalReason::TooLong,
                format!("a rule has at most {AUTOMATION_CONDITIONS_MAX} conditions"),
            );
        }
        for (at, condition) in self.conditions.iter().enumerate() {
            check.condition(&format!("/conditions/{at}"), condition);
        }
        if self.actions.is_empty() {
            check.refuse("/actions", RefusalReason::Required, "a rule does something");
        } else if self.actions.len() > AUTOMATION_ACTIONS_MAX {
            check.refuse(
                "/actions",
                RefusalReason::TooLong,
                format!("a rule has at most {AUTOMATION_ACTIONS_MAX} actions"),
            );
        }
        for (at, action) in self.actions.iter().enumerate() {
            check.action(&format!("/actions/{at}"), action);
        }
        check.refused.into_result()
    }
}

impl<'b> Check<'b> {
    fn refuse(&mut self, at: &str, reason: RefusalReason, detail: impl Into<String>) {
        self.refused.refuse_at(at, reason, detail);
    }

    /// Refuses at `at` a text that is blank, longer than `most` or holds U+0000.
    fn required(&mut self, at: &str, text: &str, most: usize) {
        if text.trim().is_empty() {
            self.refuse(at, RefusalReason::Required, "not blank");
        } else {
            self.text(at, text, most);
        }
    }

    /// Refuses at `at` a text longer than `most` or that holds U+0000.
    fn text(&mut self, at: &str, text: &str, most: usize) {
        if text.chars().count() > most {
            self.refuse(
                at,
                RefusalReason::TooLong,
                format!("at most {most} characters"),
            );
        } else if text.contains('\0') {
            self.refuse(at, RefusalReason::InvalidCharacters, "no U+0000");
        }
    }

    /// The property `property_id` of the board, if it is of a kind of `kinds` (any but
    /// those the server keeps where `kinds` is empty); refused at `at` otherwise.
    fn property(
        &mut self,
        at: &str,
        property_id: &str,
        kinds: &[PropertyType],
    ) -> Option<&'b CardPropertyDefinition> {
        let definitions = self.definitions;
        let Some(definition) = definitions.iter().find(|def| def.id == property_id) else {
            self.refuse(at, RefusalReason::Invalid, "no property of the board");
            return None;
        };
        let fits = if kinds.is_empty() {
            !AUTOMATIC_TYPES.contains(&definition.property_type)
        } else {
            kinds.contains(&definition.property_type)
        };
        if fits {
            Some(definition)
        } else {
            self.refuse(at, RefusalReason::Invalid, "a property of another kind");
            None
        }
    }

    /// Refuses at `at` a value a property is compared to that it cannot hold.
    fn compared(&mut self, at: &str, definition: &CardPropertyDefinition, value: &str) {
        match definition.property_type {
            PropertyType::Select | PropertyType::MultiSelect => self.option(at, definition, value),
            kind if TEXT_TYPES.contains(&kind) => self.fits(at, definition, value),
            _ => self.refuse(at, RefusalReason::Invalid, "no value of this kind compares"),
        }
    }

    fn option(&mut self, at: &str, definition: &CardPropertyDefinition, option_id: &str) {
        if !definition
            .options
            .iter()
            .any(|option| option.id == option_id)
        {
            self.refuse(
                at,
                RefusalReason::UnknownOption,
                "no option of the property",
            );
        }
    }

    /// Refuses at `at` a text its property does not take.
    fn fits(&mut self, at: &str, definition: &CardPropertyDefinition, text: &str) {
        self.text(at, text, AUTOMATION_TEXT_MAX_CHARS);
        let mut values = JsonMap::new();
        values.insert(definition.id.clone(), Value::from(text));
        if validate_card_property_kinds(&values, self.definitions).is_err() {
            self.refuse(
                at,
                RefusalReason::Invalid,
                "a value the property does not take",
            );
        }
    }

    fn user(&mut self, at: &str, user_id: &str) {
        if !is_id(user_id) {
            self.refuse(at, RefusalReason::Invalid, "no user identifier");
        }
    }

    fn person_property(&mut self, at: &str, property_id: Option<&str>) {
        if let Some(property_id) = property_id {
            let people = [PropertyType::Person, PropertyType::MultiPerson];
            self.property(at, property_id, &people);
        }
    }

    fn trigger(&mut self, trigger: &AutomationTrigger, board: &Container) {
        match trigger {
            AutomationTrigger::CardCreated { .. } | AutomationTrigger::CommentAdded => {}
            AutomationTrigger::PropertyChanged { property_id, to } => {
                if let Some(definition) = self.property("/trigger/propertyId", property_id, &[])
                    && let Some(to) = to
                {
                    self.compared("/trigger/to", definition, to);
                }
            }
            AutomationTrigger::Assigned { property_id }
            | AutomationTrigger::Unassigned { property_id } => {
                self.person_property("/trigger/propertyId", property_id.as_deref());
            }
            AutomationTrigger::DueReached => {
                if board.effective_due_date_property_id().is_none() {
                    self.refuse(
                        "/trigger",
                        RefusalReason::Invalid,
                        "the board has no due date",
                    );
                }
            }
        }
    }

    fn condition(&mut self, at: &str, condition: &AutomationCondition) {
        match condition {
            AutomationCondition::PropertyEquals { property_id, value } => {
                let property_at = format!("{at}/propertyId");
                if let Some(definition) = self.property(&property_at, property_id, &[]) {
                    self.compared(&format!("{at}/value"), definition, value);
                }
            }
            AutomationCondition::PropertyEmpty { property_id }
            | AutomationCondition::PropertyNotEmpty { property_id } => {
                self.property(&format!("{at}/propertyId"), property_id, &[]);
            }
            AutomationCondition::AssigneeIncludes {
                property_id,
                user_id,
            } => {
                self.person_property(&format!("{at}/propertyId"), property_id.as_deref());
                self.user(&format!("{at}/userId"), user_id);
            }
            AutomationCondition::IsTopLevel | AutomationCondition::IsChild => {}
        }
    }

    fn action(&mut self, at: &str, action: &AutomationAction) {
        let property_at = format!("{at}/propertyId");
        match action {
            AutomationAction::SetProperty { property_id, value } => {
                self.set_value(at, property_id, value);
            }
            AutomationAction::ClearProperty { property_id } => {
                self.property(&property_at, property_id, &[]);
            }
            AutomationAction::AddAssignee {
                property_id,
                user_id,
            }
            | AutomationAction::RemoveAssignee {
                property_id,
                user_id,
            } => {
                self.person_property(&property_at, Some(property_id));
                self.user(&format!("{at}/userId"), user_id);
            }
            AutomationAction::AddComment { text } => {
                self.required(&format!("{at}/text"), text, AUTOMATION_TEXT_MAX_CHARS);
            }
            AutomationAction::NotifyUsers {
                user_ids,
                assignees,
            } => {
                if user_ids.is_empty() && !assignees {
                    self.refuse(at, RefusalReason::Required, "somebody is told");
                }
                self.notified(at, user_ids);
            }
            AutomationAction::MoveToColumn {
                property_id,
                option_id,
            } => {
                if let Some(definition) =
                    self.property(&property_at, property_id, &[PropertyType::Select])
                {
                    self.option(&format!("{at}/optionId"), definition, option_id);
                }
            }
        }
    }

    fn set_value(&mut self, at: &str, property_id: &str, value: &AutomationValue) {
        let property_at = format!("{at}/propertyId");
        let value_at = format!("{at}/value");
        let kinds: &[PropertyType] = match value {
            AutomationValue::Text { .. } => &TEXT_TYPES,
            AutomationValue::Option { .. } => &[PropertyType::Select, PropertyType::MultiSelect],
            AutomationValue::Now | AutomationValue::Today { .. } => &[PropertyType::Date],
        };
        let Some(definition) = self.property(&property_at, property_id, kinds) else {
            return;
        };
        match value {
            AutomationValue::Text { text } => {
                self.fits(&format!("{value_at}/text"), definition, text);
            }
            AutomationValue::Option { option_id } => {
                self.option(&format!("{value_at}/optionId"), definition, option_id);
            }
            AutomationValue::Now => {}
            AutomationValue::Today { days } => {
                if !(-AUTOMATION_DAYS_MAX..=AUTOMATION_DAYS_MAX).contains(days) {
                    self.refuse(
                        &format!("{value_at}/days"),
                        RefusalReason::Invalid,
                        format!("at most {AUTOMATION_DAYS_MAX} days away"),
                    );
                }
            }
        }
    }

    fn notified(&mut self, at: &str, user_ids: &[String]) {
        if user_ids.len() > AUTOMATION_NOTIFY_MAX {
            self.refuse(
                &format!("{at}/userIds"),
                RefusalReason::TooLong,
                format!("at most {AUTOMATION_NOTIFY_MAX} people"),
            );
        }
        for (index, user_id) in user_ids.iter().enumerate() {
            self.user(&format!("{at}/userIds/{index}"), user_id);
            if user_ids[..index].contains(user_id) {
                self.refuse(
                    &format!("{at}/userIds/{index}"),
                    RefusalReason::Invalid,
                    "named twice",
                );
            }
        }
    }
}

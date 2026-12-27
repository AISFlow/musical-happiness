//! What a board's admins may set of a form, checked against the board's properties.

use std::collections::HashSet;

use serde_json::Value;

use super::{
    ASSIGNMENT_OPTIONS_MAX, BoardFormSettings, FIELD_CONDITIONS_MAX, FORM_ANSWER_MAX_CHARS,
    FORM_FIELDS_MAX, FORM_HELP_MAX_CHARS, FORM_LABEL_MAX_CHARS, FORM_TEXT_MAX_CHARS, FormField,
    RandomAssignment,
    condition::{Asked, Standing},
    is_asked_type,
};
use crate::allowlist::property_holds_nul;
use crate::card_property::check_value_of;
use crate::json_types::PropertyValueRef;
use crate::{
    CardPropertyDefinition, JsonMap, JsonMapMut, PropertyType, RefusalReason, Refusals,
    clear_values_of_another_kind,
};

impl BoardFormSettings {
    /// Checks the settings against `definitions`, the properties of the form's board.
    ///
    /// # Errors
    ///
    /// Returns every member that is refused: a title that is blank or too long, a text
    /// that is too long or holds U+0000, consent required with no text, too many fields,
    /// a field of no property of the board or of one a form does not ask for, a property
    /// asked twice, more than five rules of a field, a rule that is not on an earlier field
    /// of a kind it may be asked of or names no value of it, a value set unasked that is of
    /// no such property, is asked by the form, or does not fit its property, and an
    /// assignment that is not of a `select` property the form neither asks nor sets, or
    /// draws from options it has not.
    pub fn check(&self, definitions: &[CardPropertyDefinition]) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if self.title.trim().is_empty() {
            refused.refuse("title", RefusalReason::Required, "a form has a title");
        }
        let texts = [
            ("title", &self.title, FORM_LABEL_MAX_CHARS),
            ("description", &self.description, FORM_TEXT_MAX_CHARS),
            ("submitLabel", &self.submit_label, FORM_LABEL_MAX_CHARS),
            (
                "thankYouMessage",
                &self.thank_you_message,
                FORM_TEXT_MAX_CHARS,
            ),
            (
                "titleFieldLabel",
                &self.title_field_label,
                FORM_LABEL_MAX_CHARS,
            ),
            ("consentText", &self.consent_text, FORM_TEXT_MAX_CHARS),
        ];
        for (member, text, most) in texts {
            check_text(&mut refused, &format!("/{member}"), text, most);
        }
        if self.consent_required && self.consent_text.trim().is_empty() {
            refused.refuse(
                "consentText",
                RefusalReason::Required,
                "a form that asks for consent says what is agreed to",
            );
        }
        check_fields(&mut refused, &self.fields, definitions);
        let asked: HashSet<&str> = self
            .fields
            .iter()
            .map(|field| field.property_id.as_str())
            .collect();
        check_defaults(&mut refused, &self.default_properties, &asked, definitions);
        if let Some(assignment) = &self.random_assignment {
            let set = |id: &str| asked.contains(id) || self.default_properties.contains_key(id);
            check_assignment(&mut refused, assignment, set, definitions);
        }
        refused.into_result()
    }

    /// The settings with what no longer fits the board's properties `definitions` taken
    /// away, as whoever fills the form in already goes without it ([`PublicBoardForm::of`]
    /// and [`submitted_values`]): a field of a property gone or of a kind a form does not
    /// ask for, or that its rules can no longer show, and the rules that say nothing any
    /// more of one they still can (`FormField::as_the_board_is`); a value set unasked
    /// of such a property, or that no longer fits it; and the options of the assignment
    /// that its `select` property no longer has, or the assignment once none is left or
    /// its property is gone. What is kept passes [`BoardFormSettings::check`] against
    /// `definitions` if the settings passed it when they were stored.
    ///
    /// [`PublicBoardForm::of`]: super::PublicBoardForm::of
    /// [`submitted_values`]: super::submitted_values
    #[must_use]
    pub fn pruned(mut self, definitions: &[CardPropertyDefinition]) -> Self {
        let mut fields: Vec<FormField> = Vec::with_capacity(self.fields.len());
        for field in std::mem::take(&mut self.fields) {
            if asked_definition(definitions, &field.property_id).is_none()
                || asked_by(&fields, &field.property_id).is_some()
            {
                continue;
            }
            if let Some(field) = field.as_the_board_is(|id| asked_by(&fields, id), definitions) {
                fields.push(field);
            }
        }
        self.fields = fields;
        let asked: HashSet<&str> = self
            .fields
            .iter()
            .map(|field| field.property_id.as_str())
            .collect();
        let defaults = JsonMapMut::from(&mut self.default_properties).0;
        defaults.retain(|id, _| {
            !asked.contains(id.as_str()) && asked_definition(definitions, id).is_some()
        });
        clear_values_of_another_kind(&mut *defaults, definitions);
        defaults.retain(|id, value| {
            !value.is_null()
                && asked_definition(definitions, id).is_some_and(|definition| {
                    check_value(definition, PropertyValueRef(value)).is_ok()
                })
        });
        let set = |id: &str| asked.contains(id) || self.default_properties.contains_key(id);
        self.random_assignment = self
            .random_assignment
            .take()
            .filter(|assignment| !set(&assignment.property_id))
            .and_then(|assignment| assignment.pruned(definitions));
        self
    }
}

impl RandomAssignment {
    /// The assignment with only the options its `select` property still has, each once;
    /// `None` if the property is gone, is no `select`, or has none of them left.
    fn pruned(mut self, definitions: &[CardPropertyDefinition]) -> Option<Self> {
        let definition = definitions.iter().find(|definition| {
            definition.id == self.property_id && definition.property_type == PropertyType::Select
        })?;
        let mut seen: HashSet<String> = HashSet::with_capacity(self.option_ids.len());
        self.option_ids
            .retain(|option| is_value_of(definition, option) && seen.insert(option.clone()));
        (!self.option_ids.is_empty()).then_some(self)
    }
}

/// Refuses `text` at `pointer` if it is longer than `most` characters or holds U+0000.
fn check_text(refused: &mut Refusals, pointer: &str, text: &str, most: usize) {
    if text.chars().count() > most {
        refused.refuse_at(
            pointer,
            RefusalReason::TooLong,
            format!("at most {most} characters"),
        );
    }
    if text.contains('\0') {
        refused.refuse_at(
            pointer,
            RefusalReason::InvalidCharacters,
            "the text holds the character U+0000",
        );
    }
}

/// The property of the board `id` names, if a form may ask for it.
pub(super) fn asked_definition<'d>(
    definitions: &'d [CardPropertyDefinition],
    id: &str,
) -> Option<&'d CardPropertyDefinition> {
    definitions
        .iter()
        .find(|definition| definition.id == id && is_asked_type(definition.property_type))
}

fn check_fields(
    refused: &mut Refusals,
    fields: &[FormField],
    definitions: &[CardPropertyDefinition],
) {
    if fields.len() > FORM_FIELDS_MAX {
        refused.refuse(
            "fields",
            RefusalReason::TooLong,
            format!("a form asks at most {FORM_FIELDS_MAX} properties"),
        );
        return;
    }
    for (index, field) in fields.iter().enumerate() {
        let at = format!("/fields/{index}");
        check_text(
            refused,
            &format!("{at}/label"),
            &field.label,
            FORM_LABEL_MAX_CHARS,
        );
        check_text(
            refused,
            &format!("{at}/helpText"),
            &field.help_text,
            FORM_HELP_MAX_CHARS,
        );
        if asked_definition(definitions, &field.property_id).is_none() {
            refused.refuse_at(
                format!("{at}/propertyId"),
                RefusalReason::Invalid,
                "names no property of the board that a form asks for",
            );
        } else if fields[..index]
            .iter()
            .any(|earlier| earlier.property_id == field.property_id)
        {
            refused.refuse_at(
                format!("{at}/propertyId"),
                RefusalReason::Invalid,
                "the form asks for this property already",
            );
        }
        check_rules(refused, &at, field, &fields[..index], definitions);
    }
}

/// Refuses the rules of `field`, the one at the pointer `at`, that name no value of a
/// field among `earlier`, or more of them than a field waits on. That an answer is not an
/// option which went is taken where the earlier field is hidden at times: the rule then
/// asks that the field is shown.
fn check_rules(
    refused: &mut Refusals,
    at: &str,
    field: &FormField,
    earlier: &[FormField],
    definitions: &[CardPropertyDefinition],
) {
    if field.rules().count() > FIELD_CONDITIONS_MAX {
        refused.refuse_at(
            format!("{at}/conditions"),
            RefusalReason::TooLong,
            format!("a field waits on at most {FIELD_CONDITIONS_MAX} rules"),
        );
        return;
    }
    let first = field
        .show_when
        .iter()
        .map(|rule| ("showWhen".to_owned(), rule));
    let more = field.conditions.iter().enumerate();
    let more = more.map(|(index, rule)| (format!("conditions/{index}"), rule));
    for (member, rule) in first.chain(more) {
        let standing = rule.standing(|id| asked_by(earlier, id), definitions);
        if !matches!(standing, Standing::Live | Standing::WhileShown) {
            refused.refuse_at(
                format!("{at}/{member}"),
                RefusalReason::Invalid,
                "asks something of an earlier field of the form that it may be asked, and \
                 names a value of it where it compares with one",
            );
        }
    }
}

/// How one of `fields` asks for the property `id`, if one does.
fn asked_by(fields: &[FormField], id: &str) -> Option<Asked> {
    let field = fields.iter().find(|field| field.property_id == id)?;
    Some(Asked::by(field.rules()))
}

/// Whether `value` is an option of a `select` or `multiSelect` property, or a state of a
/// `checkbox`.
pub(super) fn is_value_of(definition: &CardPropertyDefinition, value: &str) -> bool {
    match definition.property_type {
        PropertyType::Select | PropertyType::MultiSelect => {
            definition.options.iter().any(|option| option.id == value)
        }
        PropertyType::Checkbox => matches!(value, "true" | "false"),
        _ => false,
    }
}

fn check_defaults(
    refused: &mut Refusals,
    defaults: &JsonMap,
    asked: &HashSet<&str>,
    definitions: &[CardPropertyDefinition],
) {
    for (id, value) in defaults {
        let Some(definition) = asked_definition(definitions, id) else {
            refused.refuse_within(
                "defaultProperties",
                id,
                RefusalReason::Invalid,
                "names no property of the board that a form sets",
            );
            continue;
        };
        if asked.contains(id.as_str()) {
            refused.refuse_within(
                "defaultProperties",
                id,
                RefusalReason::Invalid,
                "the form asks for this property",
            );
        } else if let Err(detail) = check_value(definition, PropertyValueRef(value)) {
            refused.refuse_within("defaultProperties", id, RefusalReason::Invalid, detail);
        }
    }
}

/// Checks `value` as the value of `definition`: its shape, its kind, and that no text of
/// it is longer than an answer may be or holds U+0000. A text and a phone number are a
/// text or nothing (`null`), never a list, and no choice of a `multiSelect` is empty. The
/// value is only read: an answer of a stranger is not copied before it is let in.
///
/// # Errors
///
/// Returns what is wrong with it, in English.
pub(super) fn check_value(
    definition: &CardPropertyDefinition,
    value: PropertyValueRef<'_>,
) -> Result<(), String> {
    let texts: Vec<&str> = match value.0 {
        Value::String(text) => vec![text],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if texts
        .iter()
        .any(|text| text.chars().count() > FORM_ANSWER_MAX_CHARS)
    {
        return Err(format!("at most {FORM_ANSWER_MAX_CHARS} characters"));
    }
    if property_holds_nul(value) {
        return Err("the value holds the character U+0000".to_owned());
    }
    match definition.property_type {
        PropertyType::Text | PropertyType::Phone if !(value.0.is_string() || value.0.is_null()) => {
            return Err("a text".to_owned());
        }
        PropertyType::MultiSelect
            if value
                .0
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item == "")) =>
        {
            return Err("a list of the property's option IDs".to_owned());
        }
        _ => {}
    }
    check_value_of(definition, value).map_err(|error| error.to_string())
}

fn check_assignment(
    refused: &mut Refusals,
    assignment: &RandomAssignment,
    set_otherwise: impl Fn(&str) -> bool,
    definitions: &[CardPropertyDefinition],
) {
    let definition = definitions.iter().find(|definition| {
        definition.id == assignment.property_id && definition.property_type == PropertyType::Select
    });
    let Some(definition) = definition else {
        refused.refuse_at(
            "/randomAssignment/propertyId",
            RefusalReason::Invalid,
            "names no select property of the board",
        );
        return;
    };
    if set_otherwise(&assignment.property_id) {
        refused.refuse_at(
            "/randomAssignment/propertyId",
            RefusalReason::Invalid,
            "the form asks for or sets this property already",
        );
    }
    let options = &assignment.option_ids;
    if options.is_empty() {
        refused.refuse_at(
            "/randomAssignment/optionIds",
            RefusalReason::Required,
            "an assignment draws from at least one option",
        );
    } else if options.len() > ASSIGNMENT_OPTIONS_MAX {
        refused.refuse_at(
            "/randomAssignment/optionIds",
            RefusalReason::TooLong,
            format!("an assignment draws from at most {ASSIGNMENT_OPTIONS_MAX} options"),
        );
    }
    for (index, option) in options.iter().enumerate() {
        if !is_value_of(definition, option) || options[..index].contains(option) {
            refused.refuse_at(
                format!("/randomAssignment/optionIds/{index}"),
                RefusalReason::Invalid,
                "names an option of the property, once",
            );
        }
    }
}

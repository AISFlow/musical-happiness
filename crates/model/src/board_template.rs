//! Database card templates (`board_card_templates`) and scheduled recurring auto-creation.

mod schedule;

pub use schedule::{
    ParseTemplateRecurrenceKindError, TemplateRecurrence, TemplateRecurrenceKind,
    card_icon_for_template, parse_hhmm, render_title_pattern, resolve_iana_tz,
};

use serde::{Deserialize, Serialize};

use crate::JsonMap;
use crate::card_property::{
    CardPropertyDefinition, check_card_property_values, validate_card_property_kinds,
};
use crate::refusal::{RefusalReason, Refusals};

/// Maximum number of database card templates allowed on a single board.
pub const CARD_TEMPLATES_PER_BOARD: usize = 30;
/// Maximum character count of a card template name.
pub const CARD_TEMPLATE_NAME_MAX_CHARS: usize = 120;
/// Maximum character count of a card template icon.
pub const CARD_TEMPLATE_ICON_MAX_CHARS: usize = 32;
/// Maximum character count of a card template title pattern.
pub const CARD_TEMPLATE_TITLE_PATTERN_MAX_CHARS: usize = 200;
/// Maximum UTF-8 byte length of a card template Markdown body (`64 KiB`).
pub const CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES: usize = 65_536;

/// A reusable database card template belonging to a board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BoardCardTemplate {
    /// Template identifier.
    pub id: String,
    /// Workspace identifier.
    pub workspace_id: String,
    /// Board identifier.
    pub board_id: String,
    /// Template display name (`1..=120` chars).
    #[schema(min_length = 1, max_length = 120)]
    pub name: String,
    /// Optional icon string (`<= 32` chars).
    #[schema(max_length = 32)]
    pub icon: String,
    /// Card title pattern (`<= 200` chars), supporting `{{date}}` and `{{week}}`.
    #[schema(max_length = 200)]
    pub title_pattern: String,
    /// Default property values copied to instantiated cards.
    #[schema(value_type = Object)]
    pub default_properties: JsonMap,
    /// Default Markdown body parsed when instantiating cards (at most 65,536 UTF-8 bytes).
    pub body_markdown: String,
    /// Whether this template is the board's default card template.
    pub is_default: bool,
    /// Optional recurring schedule for automatic card creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub recurrence: Option<TemplateRecurrence>,
    /// Next scheduled UTC timestamp in Unix milliseconds, present while recurring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub next_run_at: Option<i64>,
    /// Identifier of the user who made the template or saved it last, in whose name its
    /// recurring runs make their cards; empty if erased.
    pub created_by: String,
    /// Creation time in Unix milliseconds.
    pub created_at: i64,
    /// Last update time in Unix milliseconds.
    pub updated_at: i64,
    /// Its last due run, if it made no card: until a run makes one or the template is
    /// saved again (which makes whoever saves it its author).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub skipped: Option<TemplateSkip>,
}

/// A due run of a recurring card template that made no card: its author may no longer
/// make cards on its board, say, or its card could not be made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSkip {
    /// When, in Unix milliseconds.
    pub at: i64,
    /// Why, for people.
    pub reason: String,
}

/// Request payload for creating a board card template.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct NewBoardCardTemplate {
    /// Template display name (`1..=120` chars).
    #[schema(min_length = 1, max_length = 120)]
    pub name: String,
    /// Optional icon string (`<= 32` chars).
    #[schema(max_length = 32)]
    pub icon: String,
    /// Optional title pattern (`<= 200` chars), supporting `{{date}}` and `{{week}}`.
    #[schema(max_length = 200)]
    pub title_pattern: String,
    /// Default property values keyed by board property ID.
    #[schema(value_type = Object)]
    pub default_properties: JsonMap,
    /// Default Markdown body (at most 65,536 UTF-8 bytes).
    pub body_markdown: String,
    /// Whether this template becomes the board's default template.
    pub is_default: bool,
    /// Optional recurring auto-creation schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<TemplateRecurrence>,
}

impl NewBoardCardTemplate {
    /// Validates shape and bounds of a create request.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        check_name(&self.name, &mut refused);
        check_icon(&self.icon, &mut refused);
        check_title_pattern(&self.title_pattern, &mut refused);
        check_body_markdown(&self.body_markdown, &mut refused);
        if let Err(prop_refusals) =
            check_card_property_values(&self.default_properties, "defaultProperties")
        {
            refused.extend(prop_refusals);
        }
        if let Some(recurrence) = &self.recurrence {
            recurrence.check_into("recurrence", &mut refused);
        }
        refused.into_result()
    }
}

/// Partial update payload for a board card template.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct BoardCardTemplatePatch {
    /// Updated template name (`1..=120` chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 1, max_length = 120)]
    pub name: Option<String>,
    /// Updated icon string (`<= 32` chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 32)]
    pub icon: Option<String>,
    /// Updated title pattern (`<= 200` chars).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(max_length = 200)]
    pub title_pattern: Option<String>,
    /// Replacement default property map.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub default_properties: Option<JsonMap>,
    /// Replacement Markdown body (at most 65,536 UTF-8 bytes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_markdown: Option<String>,
    /// Toggle whether this template is the board's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
    /// Change recurrence: omitted keeps it, `null` clears it, object sets it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::serde_util::nullable_patch"
    )]
    #[schema(value_type = Option<TemplateRecurrence>)]
    pub recurrence: Option<Option<TemplateRecurrence>>,
}

impl BoardCardTemplatePatch {
    /// Validates shape and bounds of every present patch field.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid field.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Some(name) = &self.name {
            check_name(name, &mut refused);
        }
        if let Some(icon) = &self.icon {
            check_icon(icon, &mut refused);
        }
        if let Some(pattern) = &self.title_pattern {
            check_title_pattern(pattern, &mut refused);
        }
        if let Some(markdown) = &self.body_markdown {
            check_body_markdown(markdown, &mut refused);
        }
        if let Some(props) = &self.default_properties
            && let Err(prop_refusals) = check_card_property_values(props, "defaultProperties")
        {
            refused.extend(prop_refusals);
        }
        if let Some(Some(recurrence)) = &self.recurrence {
            recurrence.check_into("recurrence", &mut refused);
        }
        refused.into_result()
    }
}

/// Optional overrides when instantiating a card from a board card template.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct InstantiateCardTemplateRequest {
    /// Optional explicit card title overriding the template's `titlePattern`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional parent card identifier on the same board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// Optional extra property overrides merged onto `defaultProperties`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub properties: Option<JsonMap>,
    /// Optional IANA time zone for `{{date}}` / `{{week}}` expansion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
}

impl InstantiateCardTemplateRequest {
    /// Validates the instantiation override payload.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] if any override field is invalid.
    pub fn check_request(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::new();
        if let Some(title) = &self.title
            && title.contains('\0')
        {
            refused.refuse("title", RefusalReason::Invalid, "title cannot hold U+0000");
        }
        if let Some(props) = &self.properties
            && let Err(prop_refusals) = check_card_property_values(props, "properties")
        {
            refused.extend(prop_refusals);
        }
        if let Some(tz) = &self.time_zone
            && !tz.is_empty()
            && tz != "auto"
            && resolve_iana_tz(tz).is_none()
        {
            refused.refuse(
                "timeZone",
                RefusalReason::Invalid,
                "timeZone must be a valid IANA time zone",
            );
        }
        refused.into_result()
    }
}

/// Checks template `default_properties` against the board's current `card_properties`.
///
/// # Errors
///
/// Returns [`Refusals`] pointing at `/defaultProperties/<id>` if any value mismatches its
/// property kind.
pub fn check_template_properties_against_board(
    values: &JsonMap,
    definitions: &[CardPropertyDefinition],
) -> Result<(), Refusals> {
    if let Err(error) = validate_card_property_kinds(values, definitions) {
        let mut refused = Refusals::new();
        let detail = error.to_string();
        match &error {
            crate::CardPropertyError::NotADateValue { id }
            | crate::CardPropertyError::DateValueOfOtherProperty { id }
            | crate::CardPropertyError::RelationValueOfOtherProperty { id }
            | crate::CardPropertyError::ComputedValue { id }
            | crate::CardPropertyError::InvalidTypedValue { id, .. } => {
                refused.refuse_within("defaultProperties", id, RefusalReason::Invalid, detail);
            }
            _ => refused.refuse("defaultProperties", RefusalReason::Invalid, detail),
        }
        return Err(refused);
    }
    Ok(())
}

fn check_name(name: &str, refused: &mut Refusals) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        refused.refuse("name", RefusalReason::Required, "template name is required");
    } else if name.contains('\0') {
        refused.refuse("name", RefusalReason::Invalid, "name cannot hold U+0000");
    } else if trimmed.chars().count() > CARD_TEMPLATE_NAME_MAX_CHARS {
        refused.refuse(
            "name",
            RefusalReason::TooLong,
            format!("template name is at most {CARD_TEMPLATE_NAME_MAX_CHARS} characters"),
        );
    }
}

fn check_icon(icon: &str, refused: &mut Refusals) {
    if icon.contains('\0') {
        refused.refuse("icon", RefusalReason::Invalid, "icon cannot hold U+0000");
    } else if icon.chars().count() > CARD_TEMPLATE_ICON_MAX_CHARS {
        refused.refuse(
            "icon",
            RefusalReason::TooLong,
            format!("template icon is at most {CARD_TEMPLATE_ICON_MAX_CHARS} characters"),
        );
    }
}

fn check_title_pattern(pattern: &str, refused: &mut Refusals) {
    if pattern.contains('\0') {
        refused.refuse(
            "titlePattern",
            RefusalReason::Invalid,
            "titlePattern cannot hold U+0000",
        );
    } else if pattern.chars().count() > CARD_TEMPLATE_TITLE_PATTERN_MAX_CHARS {
        refused.refuse(
            "titlePattern",
            RefusalReason::TooLong,
            format!("titlePattern is at most {CARD_TEMPLATE_TITLE_PATTERN_MAX_CHARS} characters"),
        );
    }
}

fn check_body_markdown(markdown: &str, refused: &mut Refusals) {
    if markdown.contains('\0') {
        refused.refuse(
            "bodyMarkdown",
            RefusalReason::Invalid,
            "bodyMarkdown cannot hold U+0000",
        );
    } else if markdown.len() > CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES {
        refused.refuse(
            "bodyMarkdown",
            RefusalReason::TooLong,
            format!("bodyMarkdown is at most {CARD_TEMPLATE_BODY_MARKDOWN_MAX_BYTES} bytes"),
        );
    }
}

#[cfg(test)]
mod tests;

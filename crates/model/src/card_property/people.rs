//! The people a card's properties name: whom a card is given to, and what a reader by
//! a read token alone is told of the properties that name users.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::block::BlockFields;
use crate::{JsonMap, JsonMapMut, JsonMapRef};

use super::{CardPropertyDefinition, PropertyType};

/// The users that the values of a card name in the properties of its board that hold
/// whom the card is given to (`person`, `multiPerson`), each once, in the order of the
/// definitions. A value is a user, or a list of users; anything else names nobody, and
/// so does a text that is no identifier ([`crate::is_id`]): a value of a person is
/// checked to be a text alone, and what is read here is bound as an identifier.
#[must_use]
pub fn assigned_users<'v>(
    JsonMapRef(values): JsonMapRef<'v>,
    definitions: &[CardPropertyDefinition],
) -> Vec<&'v str> {
    let mut users: Vec<&str> = Vec::new();
    for definition in definitions {
        if definition.id.is_empty() || !definition.property_type.is_assigned_person() {
            continue;
        }
        let named: Vec<&str> = match values.get(&definition.id) {
            Some(Value::String(user)) => vec![user.as_str()],
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for user in named {
            if crate::is_id(user) && !users.contains(&user) {
                users.push(user);
            }
        }
    }
    users
}

/// The members of a view's `fields` that are lists of the groups (the options, or for a
/// person property the users) the view shows, hides or folds.
const VIEW_GROUP_LISTS: [&str; 3] = ["visibleGroups", "hiddenGroups", "collapsedGroups"];

/// The member of a view's `fields` that is keyed by the groups the view shows.
const VIEW_GROUP_KEYED: &str = "groupCalculations";

/// The property of a view's filter that is the card's title, defined by no board.
const TITLE: &str = "title";

/// The properties of a board as whoever reads it by its read token alone may be told of
/// them: which ones it defines, which of those name users, and the options of those a
/// view may group by without naming anybody.
///
/// Such a reader is not told who the server's users are: the values of person properties go
/// to them emptied, one empty string for each user, so that how many people a card has
/// still shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonProperties {
    defined: BTreeSet<String>,
    people: BTreeSet<String>,
    /// The identifiers of the options of each `select` property.
    options: BTreeMap<String, BTreeSet<String>>,
}

impl PersonProperties {
    /// The properties among a board's definitions.
    #[must_use]
    pub fn of(definitions: &[CardPropertyDefinition]) -> Self {
        let mut properties = Self::default();
        for definition in definitions {
            if definition.id.is_empty() {
                continue;
            }
            properties.defined.insert(definition.id.clone());
            if definition.property_type.names_people() {
                properties.people.insert(definition.id.clone());
            }
            if definition.property_type == PropertyType::Select {
                let ids = definition.options.iter().filter(|opt| !opt.id.is_empty());
                let ids = ids.map(|opt| opt.id.clone()).collect();
                properties.options.insert(definition.id.clone(), ids);
            }
        }
        properties
    }

    /// Empties the users that a card's property values name: a text becomes the empty
    /// text, and each text of a list the empty text. A value of a property the board no
    /// longer defines goes: a person property that was deleted leaves its users behind,
    /// and nothing shows such a value.
    pub fn hide_values(&self, JsonMapMut(values): JsonMapMut<'_>) {
        values.retain(|id, _| self.defined.contains(id));
        for (id, value) in values.iter_mut() {
            if self.people.contains(id) {
                hide_users(value);
            }
        }
    }

    /// Empties the users that a view's `fields` name. In the clauses of its filter
    /// (`filter`, a group `{operation, filters}` whose filters are groups or clauses
    /// `{propertyId, condition, values}`) the values compared with a person property
    /// become empty strings. A view grouped by a person property (`groupBy`) keeps of
    /// its lists of groups (`visibleGroups`, `hiddenGroups`, `collapsedGroups`)
    /// and of `groupCalculations` only the group of the cards without a value, the
    /// empty string: an emptied user would be taken for it.
    ///
    /// A property the board no longer defines may have been a person property, whose
    /// users the view still names: it counts as one. The card's title (`title`), which
    /// is no definition, names nobody. The lists of groups keep only the options of the
    /// `select` property the view groups by, and the empty string: a view grouped by
    /// anything else (or by nothing) is grouped by the app by a property of its choosing,
    /// a person property among them, whose users the lists may hold.
    pub fn hide_view_fields(&self, fields: &mut JsonMap) {
        let shared = crate::view_fields::SHARED_VIEW_MEMBERS;
        fields.0.retain(|name, _| shared.contains(&name.as_str()));
        if let Some(filter) = fields.view_filter_mut() {
            self.hide_filter_values(filter.0);
        }
        let options = fields
            .get_str("groupBy")
            .and_then(|id| self.options.get(id))
            .cloned();
        let shown = |group: &str| {
            group.is_empty() || options.as_ref().is_some_and(|ids| ids.contains(group))
        };
        for list in VIEW_GROUP_LISTS {
            if let Some(Value::Array(groups)) = fields.0.get_mut(list) {
                groups.retain(|group| group.as_str().is_some_and(shown));
            } else {
                fields.remove(list);
            }
        }
        if let Some(Value::Object(groups)) = fields.0.get_mut(VIEW_GROUP_KEYED) {
            groups.retain(|group, _| shown(group));
        } else {
            fields.remove(VIEW_GROUP_KEYED);
        }
    }

    /// Whether the values of the property may be users: it is a person property, or
    /// one the board does not define (any more).
    fn may_name_people(&self, id: &str) -> bool {
        self.people.contains(id) || !self.defined.contains(id)
    }

    /// See [`Self::hide_view_fields`].
    fn hide_filter_values(&self, filter: &mut Map<String, Value>) {
        if let Some(filters) = filter.get_mut("filters").and_then(Value::as_array_mut) {
            for child in filters.iter_mut().filter_map(Value::as_object_mut) {
                self.hide_filter_values(child);
            }
            return;
        }
        let names_a_person = filter
            .get("propertyId")
            .and_then(Value::as_str)
            .is_some_and(|id| id != TITLE && self.may_name_people(id));
        if names_a_person && let Some(values) = filter.get_mut("values") {
            hide_users(values);
        }
    }
}

/// Empties a text, or each text of a list; leaves anything else as it is.
fn hide_users(value: &mut Value) {
    if let Value::String(user) = value {
        user.clear();
    } else if let Value::Array(users) = value {
        for user in users {
            if let Value::String(user) = user {
                user.clear();
            }
        }
    }
}

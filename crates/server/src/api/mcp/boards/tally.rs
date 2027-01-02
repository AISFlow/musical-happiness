//! What `get_board_insights` counts of the cards of a board.

use std::collections::BTreeMap;

use fvoci_model::scheduling::deadline::{deadline_point, due_mode_of};
use fvoci_model::{Card, Container, PropertyType, add_days, assigned_users, is_card_done};

use super::{
    ASSIGNEES_GIVEN_MAX, AssigneeCounts, BoardInsights, CardCounts, OptionCounts, PropertyCounts,
    SOON_DAYS,
};

/// What is counted of the cards of a board, one after another.
pub(super) struct Tally<'a> {
    board: &'a Container,
    /// The time, and the day it is for the caller.
    now: (i64, &'a str),
    /// The last day that is soon.
    soon: String,
    cards: CardCounts,
    properties: Vec<PropertyCounts<'a>>,
    assignees: BTreeMap<String, AssigneeCounts>,
    /// Whether the board has more cards than were counted.
    pub(super) truncated: bool,
}

impl<'a> Tally<'a> {
    pub(super) fn of(board: &'a Container, now: (i64, &'a str)) -> Self {
        let properties = board
            .card_properties
            .iter()
            .filter(|property| {
                matches!(
                    property.property_type,
                    PropertyType::Select | PropertyType::MultiSelect
                )
            })
            .map(|property| PropertyCounts {
                property_id: &property.id,
                name: &property.name,
                options: property
                    .options
                    .iter()
                    .map(|option| OptionCounts {
                        option_id: &option.id,
                        label: &option.label,
                        cards: 0,
                        open: 0,
                    })
                    .collect(),
                unset: 0,
            })
            .collect();
        Self {
            board,
            now,
            soon: add_days(now.1, SOON_DAYS).unwrap_or_else(|| now.1.to_owned()),
            cards: CardCounts::default(),
            properties,
            assignees: BTreeMap::new(),
            truncated: false,
        }
    }

    /// Counts `card`, a time of which is on the day `day` says.
    pub(super) fn add(&mut self, card: &Card, day: &impl Fn(i64) -> Option<String>) {
        let definitions = &self.board.card_properties;
        let done = is_card_done(&card.properties, definitions, self.board.done_when.as_ref());
        let open = u32::from(!done);
        let overdue = u32::from(!done && self.count_due(card, day));
        self.cards.total += 1;
        self.cards.completed += u32::from(done);
        self.cards.open += open;
        for counted in &mut self.properties {
            let value = card.properties.0.get(counted.property_id);
            let chosen: Vec<&str> = match value.and_then(|value| value.as_array()) {
                Some(values) => values.iter().filter_map(|value| value.as_str()).collect(),
                None => value.and_then(|value| value.as_str()).into_iter().collect(),
            };
            let mut found = false;
            for option in &mut counted.options {
                if chosen.contains(&option.option_id) {
                    option.cards += 1;
                    option.open += open;
                    found = true;
                }
            }
            counted.unset += u32::from(!found);
        }
        let people = assigned_users((&card.properties).into(), definitions);
        self.cards.unassigned += u32::from(people.is_empty() && !done);
        for person in people {
            let counted =
                self.assignees
                    .entry(person.to_owned())
                    .or_insert_with(|| AssigneeCounts {
                        user_id: person.to_owned(),
                        ..AssigneeCounts::default()
                    });
            counted.cards += 1;
            counted.open += open;
            counted.overdue += overdue;
        }
    }

    /// Counts when the open `card` is due; whether it is overdue.
    fn count_due(&mut self, card: &Card, day: &impl Fn(i64) -> Option<String>) -> bool {
        let named = self.board.effective_due_date_property_id();
        let mode = due_mode_of(&self.board.card_properties, named);
        let Some(due) = deadline_point(&card.properties, named, mode) else {
            self.cards.no_due_date += 1;
            return false;
        };
        let (now, today) = self.now;
        let overdue = due
            .due_millis
            .map_or_else(|| due.due_date.as_str() < today, |millis| millis < now);
        let due_day = due.due_millis.and_then(day).unwrap_or(due.due_date);
        self.cards.overdue += u32::from(overdue);
        self.cards.due_soon += u32::from(!overdue && due_day <= self.soon);
        overdue
    }

    pub(super) fn told(self) -> BoardInsights<'a> {
        let mut cards = self.cards;
        let has_done_rule = self.board.done_when.is_some();
        cards.completed_percent = (cards.completed * 100)
            .checked_div(cards.total)
            .filter(|_| has_done_rule);
        let mut by_assignee: Vec<AssigneeCounts> = self.assignees.into_values().collect();
        by_assignee.sort_by_key(|counted| std::cmp::Reverse((counted.open, counted.cards)));
        let assignees_truncated = by_assignee.len() > ASSIGNEES_GIVEN_MAX;
        by_assignee.truncate(ASSIGNEES_GIVEN_MAX);
        BoardInsights {
            board_id: &self.board.id,
            title: &self.board.title,
            today: self.now.1.to_owned(),
            has_done_rule,
            cards,
            by_property: self.properties,
            by_assignee,
            assignees_truncated,
            truncated: self.truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_people_past_the_most_told_of_are_left_out_and_said_to_be() {
        let board = Container::default();
        let mut tally = Tally::of(&board, (0, "1970-01-01"));
        for person in 0..=ASSIGNEES_GIVEN_MAX {
            let counts = AssigneeCounts::default();
            tally.assignees.insert(person.to_string(), counts);
        }
        let told = tally.told();
        assert_eq!(told.by_assignee.len(), ASSIGNEES_GIVEN_MAX);
        assert!(told.assignees_truncated);
    }
}

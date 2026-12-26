//! How far the notes of a trip are read for one answer: which bodies, and which of the
//! places they name.

use fvoci_model::{TripNote, TripNotePlace};

use super::{Bodies, ReadBody, ReadNote, ReadNotes};
use crate::api::mcp::reads::truncate_utf8_bytes;
use crate::api::mcp::text_budget::TextBudget;
use crate::app::{ListedTripNote, TripNoteWithPlaces};

/// The most places one answer of `get_trip` holds.
const PLACES_GIVEN: usize = 300;

/// The most bytes of a place's label that are given.
const LABEL_BYTES_GIVEN: usize = 300;

/// The notes of a trip while they are read.
#[derive(Debug)]
pub(super) struct Reading {
    /// What was read so far.
    pub(super) read: ReadNotes,
    /// What is left for the text of the places.
    pub(super) of_places: TextBudget,
    /// How many bytes of bodies are read yet: the one that takes it past this is the last.
    bytes_left: usize,
    /// Whether a place was left out. None after it is given, so that those given are the
    /// first.
    places_full: bool,
}

impl Reading {
    /// Of no note yet: `bytes_left` of bodies are read, and `of_places` of places given.
    pub(super) fn new(of_places: TextBudget, bytes_left: usize) -> Self {
        Self {
            read: ReadNotes::default(),
            of_places,
            bytes_left,
            places_full: false,
        }
    }

    /// The next note, if its body is to be read: while there is room for its text, in
    /// `of_bodies`, or for its places. One that is not is given without it.
    pub(super) fn take_unread(
        &mut self,
        listed: ListedTripNote,
        bodies: Bodies,
        of_bodies: &TextBudget,
    ) -> Option<TripNote> {
        let ListedTripNote { note, has_body } = listed;
        let wants_text = bodies == Bodies::InMarkdown && !of_bodies.is_spent();
        if has_body && self.bytes_left > 0 && (wants_text || !self.places_full) {
            return Some(note);
        }
        self.read.places_truncated |= has_body;
        let body = match bodies {
            Bodies::InMarkdown if has_body => Some(ReadBody::left_out()),
            Bodies::InMarkdown => Some(ReadBody::none()),
            Bodies::LeftOut => None,
        };
        self.read.notes.push(ReadNote::of(note, body));
        None
    }

    /// Takes the places of a note that was read, as many as there is room for, and gives
    /// the note back.
    pub(super) fn take_places(&mut self, stored: TripNoteWithPlaces) -> TripNote {
        self.bytes_left = self.bytes_left.saturating_sub(stored.body_bytes);
        self.read.places_truncated |= stored.may_name_more;
        for mut place in stored.places {
            let label = &mut place.place.label;
            let (kept, label_cut) = truncate_utf8_bytes(label, LABEL_BYTES_GIVEN);
            let kept = kept.len();
            label.truncate(kept);
            self.places_full = self.places_full
                || self.read.places.len() == PLACES_GIVEN
                || !self.of_places.takes(text_bytes(&place));
            self.read.places_truncated |= label_cut || self.places_full;
            if self.places_full {
                break;
            }
            self.read.places.push(place);
        }
        stored.note
    }
}

/// The bytes of the texts of `place`.
fn text_bytes(place: &TripNotePlace) -> usize {
    let optional = [&place.day_date, &place.place.time, &place.place.url];
    let optional = optional.into_iter().flatten().map(String::len);
    place.note_id.len() + place.place.label.len() + optional.sum::<usize>()
}

#[cfg(test)]
mod tests {
    use fvoci_model::{NotePlace, TripLocationSource, TripSectionKind};

    use super::*;

    fn note(id: &str) -> TripNote {
        TripNote {
            id: id.to_owned(),
            trip_id: "trip".to_owned(),
            title: String::new(),
            section_kind: TripSectionKind::Overview,
            day_date: None,
            order: String::new(),
            body: None,
            tasks_total: 0,
            tasks_done: 0,
            created_by: String::new(),
            modified_by: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn listed(id: &str) -> ListedTripNote {
        ListedTripNote {
            note: note(id),
            has_body: true,
        }
    }

    /// The note `id`, its body of ten bytes, with a place of each label and address.
    fn stored(id: &str, places: &[(&str, &str)]) -> TripNoteWithPlaces {
        let place = |&(label, url): &(&str, &str)| TripNotePlace {
            note_id: id.to_owned(),
            section_kind: TripSectionKind::Overview,
            day_date: None,
            place: NotePlace {
                ordinal: 1,
                line: 0,
                label: label.to_owned(),
                time: None,
                lat: 37.5,
                lng: 126.9,
                source: TripLocationSource::DecimalCoords,
                url: Some(url.to_owned()),
            },
        };
        TripNoteWithPlaces {
            note: note(id),
            places: places.iter().map(place).collect(),
            may_name_more: false,
            body_bytes: 10,
        }
    }

    fn labels(reading: &Reading) -> Vec<&str> {
        let places = reading.read.places.iter();
        places.map(|place| place.place.label.as_str()).collect()
    }

    #[test]
    fn no_body_is_read_once_as_many_bytes_as_may_be_were() {
        for bodies in [Bodies::InMarkdown, Bodies::LeftOut] {
            let budget = TextBudget::new();
            let mut reading = Reading::new(TextBudget::new(), 15);
            for id in ["a", "b"] {
                let read = reading.take_unread(listed(id), bodies, &budget);
                assert!(read.is_some(), "{id}: under fifteen bytes were read");
                reading.take_places(stored(id, &[("Cafe", "u")]));
            }
            assert!(!reading.read.places_truncated);
            assert_eq!(reading.take_unread(listed("c"), bodies, &budget), None);
            assert!(reading.read.places_truncated, "its places are not known");
            assert_eq!(labels(&reading), ["Cafe", "Cafe"]);
            let [left_out] = reading.read.notes.as_slice() else {
                panic!("one note is given without being read");
            };
            assert_eq!(left_out.id, "c");
            let truncated = left_out.body.as_ref().map(|body| body.body_truncated);
            assert_eq!(truncated, (bodies == Bodies::InMarkdown).then_some(true));
        }
    }

    #[test]
    fn a_note_without_a_body_leaves_nothing_out() {
        let mut reading = Reading::new(TextBudget::new(), 0);
        let empty = ListedTripNote {
            has_body: false,
            ..listed("a")
        };
        let read = reading.take_unread(empty, Bodies::InMarkdown, &TextBudget::new());
        assert_eq!(read, None);
        assert!(!reading.read.places_truncated);
        let body = reading.read.notes[0].body.as_ref().expect("a body");
        assert!(!body.body_truncated);
    }

    #[test]
    fn places_are_given_whole_up_to_the_first_without_room() {
        // The identifier, the label and the address: 1 + 4 + 5 bytes each.
        let of_places = TextBudget::new().set_aside(25);
        let mut reading = Reading::new(of_places, 100);
        let long = "u".repeat(20);
        reading.take_places(stored("a", &[("Cafe", "u:123"), ("Park", &long), ("", "")]));
        assert_eq!(labels(&reading), ["Cafe"], "none after the one left out");
        assert!(reading.read.places_truncated);

        let spent = TextBudget::new().set_aside(0);
        let read = reading.take_unread(listed("b"), Bodies::InMarkdown, &spent);
        assert_eq!(
            read, None,
            "there is room for neither its text nor its places"
        );
        let read = reading.take_unread(listed("c"), Bodies::InMarkdown, &TextBudget::new());
        assert!(read.is_some(), "it is read for its text");
        reading.take_places(stored("c", &[("", "")]));
        assert_eq!(labels(&reading), ["Cafe"], "though it would fit");
    }

    #[test]
    fn a_long_label_is_cut_between_characters_and_told() {
        let mut reading = Reading::new(TextBudget::new(), 100);
        reading.take_places(stored("a", &[(&"가".repeat(100), "u")]));
        assert!(!reading.read.places_truncated, "three hundred bytes");
        reading.take_places(stored("b", &[(&format!("a{}", "가".repeat(100)), "u")]));
        assert!(reading.read.places_truncated);
        let cut = format!("a{}", "가".repeat(99));
        assert_eq!(labels(&reading), ["가".repeat(100), cut]);
    }

    #[test]
    fn a_note_that_may_name_more_places_says_so() {
        let mut reading = Reading::new(TextBudget::new(), 100);
        let mut many = stored("a", &[("Cafe", "u")]);
        many.may_name_more = true;
        reading.take_places(many);
        assert!(reading.read.places_truncated);
        assert_eq!(labels(&reading), ["Cafe"]);
        let next = reading.take_unread(listed("b"), Bodies::LeftOut, &TextBudget::new());
        assert!(next.is_some(), "the places of the next note have room");
    }
}

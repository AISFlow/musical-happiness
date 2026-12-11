//! The protocol's two ends against each other, and the parent against frames no child of
//! this crate writes.

use std::time::Duration;

use super::assemble::{Assembler, Step};
use super::{Body, REQUEST_BYTES, Refusal, Request, note_body, note_type_body, refusal_body, tag};
use crate::Limits;
use crate::collection::{Note, NoteType, Side};
use crate::error::ProtocolError;

fn small() -> Limits {
    Limits {
        cards: 2.try_into().expect("two"),
        notes_bytes: 1_000.try_into().expect("1,000"),
        col_value_bytes: 100.try_into().expect("100"),
        ..Limits::default()
    }
}

fn created(assembler: &mut Assembler<'_>) {
    let mut body = Body::default();
    body.i64(7);
    assert!(matches!(
        assembler.frame(tag::CREATED, &body.0),
        Ok(Step::More)
    ));
}

fn garbled(result: Result<Step, ProtocolError>) -> &'static str {
    match result {
        Err(ProtocolError::Garbled(reason)) => reason,
        other => panic!("taken: {other:?}"),
    }
}

#[test]
fn a_request_reads_back_as_it_was_written_and_nothing_else_reads_as_one() {
    let request = Request {
        collection_bytes: 12_345,
        limits: small(),
        within: Duration::from_millis(1_500),
        parent: 42,
    };
    let bytes = request.encode();
    assert_eq!(bytes.len(), REQUEST_BYTES);
    assert_eq!(Request::decode(&bytes), Some(request));
    let mut zero_limit = bytes;
    zero_limit[24..28].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(Request::decode(&zero_limit), None, "no limit is zero");
    let mut other = bytes;
    other[0] = b'X';
    assert_eq!(Request::decode(&other), None, "not the magic");
}

#[test]
fn a_refusal_reads_back_its_detail_cut() {
    let limits = small();
    for refusal in [
        Refusal::TooManyCards(3),
        Refusal::NotAnki("no col".to_owned()),
        Refusal::Unreadable("x".repeat(2_000)),
        Refusal::Unavailable("no filter".to_owned()),
    ] {
        let mut assembler = Assembler::new(&limits);
        let body = refusal_body(&refusal);
        let Ok(Step::Ended(ended)) = assembler.frame(tag::REFUSAL, &body.0) else {
            panic!("a refusal");
        };
        let Err(read) = *ended else {
            panic!("a refusal");
        };
        match (&refusal, &read) {
            (Refusal::Unreadable(long), Refusal::Unreadable(cut)) => {
                assert_eq!(cut.len(), 512, "cut to its bound");
                assert!(long.starts_with(cut.as_str()), "its start");
            }
            _ => assert_eq!(read, refusal),
        }
    }
}

#[test]
fn frames_out_of_order_past_their_kind_or_past_their_counts_are_refused() {
    let limits = small();
    let mut assembler = Assembler::new(&limits);
    let card = super::card_body(&crate::Card::default());
    assert_eq!(
        garbled(assembler.frame(tag::CARD, &card.0)),
        "it does not begin with the collection's creation"
    );
    created(&mut assembler);
    assert_eq!(assembler.most(b'?'), None, "no kind");
    for _ in 0..2 {
        assert!(matches!(
            assembler.frame(tag::CARD, &card.0),
            Ok(Step::More)
        ));
    }
    assert_eq!(
        garbled(assembler.frame(tag::CARD, &card.0)),
        "it has more cards than the limit"
    );
    let mut longer = card.0.clone();
    longer.push(0);
    assert_eq!(
        garbled(Assembler::new(&limits).frame(tag::CREATED, &longer[..9])),
        "a frame holds more than its fields"
    );
}

/// A collection says at most 1,000 note types: the parent refuses the 1,001st frame.
#[test]
fn more_note_types_than_a_collection_may_have_are_refused() {
    let limits = Limits::default();
    let mut assembler = Assembler::new(&limits);
    created(&mut assembler);
    let kind = note_type_body(1, &NoteType::default());
    for _ in 0..1_000 {
        assert!(matches!(
            assembler.frame(tag::NOTE_TYPE, &kind.0),
            Ok(Step::More)
        ));
    }
    assert_eq!(
        garbled(assembler.frame(tag::NOTE_TYPE, &kind.0)),
        "it has more note types than a collection may"
    );
}

fn note(tags: &[&str], text: &str) -> Note {
    Note {
        model: 1,
        tags: tags.iter().map(|&tag| tag.to_owned()).collect(),
        fields: Ok(vec![Side {
            text: text.to_owned(),
            media: Vec::new(),
        }]),
    }
}

#[test]
fn notes_are_charged_to_their_budget_and_checked_against_what_a_card_keeps() {
    let limits = small();
    let mut assembler = Assembler::new(&limits);
    created(&mut assembler);
    let first = note_body(1, &note(&["a"], &"x".repeat(600)));
    assert!(matches!(
        assembler.frame(tag::NOTE, &first.0),
        Ok(Step::More)
    ));
    let second = note_body(2, &note(&["a"], &"x".repeat(600)));
    assert_eq!(
        garbled(assembler.frame(tag::NOTE, &second.0)),
        "the notes are past their budget"
    );
    for (tags, text) in [
        (vec!["bad\u{7}tag"], "x".to_owned()),
        (vec![""], "x".to_owned()),
        (vec!["t"; 21], "x".to_owned()),
        (vec!["t"], "x".repeat(10_001)),
    ] {
        let mut assembler = Assembler::new(&limits);
        created(&mut assembler);
        let body = note_body(3, &note(&tags, &text));
        assert_eq!(
            garbled(assembler.frame(tag::NOTE, &body.0)),
            "a note is cut or past its bounds",
            "{tags:?}"
        );
    }
    let mut assembler = Assembler::new(&limits);
    created(&mut assembler);
    let mut left_out = note_body(4, &note(&["kept"], "x"));
    // A note left out with tags: the flag of its fields set to 1 after them.
    let at = left_out.0.len() - (4 + 1 + 4 + 4);
    left_out.0.truncate(at);
    left_out.u8(1).str("why");
    assert_eq!(
        garbled(assembler.frame(tag::NOTE, &left_out.0)),
        "a note is cut or past its bounds"
    );
}

#[test]
fn an_answer_within_the_limits_is_within_the_bound() {
    let limits = Limits::default();
    let bound = Assembler::bound(&limits);
    assert!(bound > limits.notes_bytes.get(), "{bound}");
    assert!(bound < 4 * limits.notes_bytes.get(), "{bound}");
}

#[test]
fn a_template_shows_each_field_once_and_none_the_note_type_lacks() {
    // A note type of two fields and one template: its question shows `front`, its
    // answer `back`.
    let frame = |front: &[u8], back: &[u8]| {
        let mut body = Body::default();
        body.i64(1).u8(0).count(2).str("Front").str("Back").count(1);
        for side in [front, back] {
            body.count(side.len());
            for &place in side {
                body.u8(place);
            }
        }
        body
    };
    let limits = Limits::default();
    let mut assembler = Assembler::new(&limits);
    created(&mut assembler);
    let body = frame(&[0], &[1]);
    assert!(matches!(
        assembler.frame(tag::NOTE_TYPE, &body.0),
        Ok(Step::More)
    ));
    for (front, back) in [
        (&[2][..], &[][..]),
        (&[0, 0][..], &[][..]),
        (&[0][..], &[0][..]),
        (&[0, 1, 1][..], &[][..]),
    ] {
        let mut assembler = Assembler::new(&limits);
        created(&mut assembler);
        let body = frame(front, back);
        assert_eq!(
            garbled(assembler.frame(tag::NOTE_TYPE, &body.0)),
            "a note type is cut or past its bounds",
            "{front:?} {back:?}"
        );
    }
}

use fvoci_model::dav::library_item::LibraryVisibility;

use super::*;

/// An item whose BibTeX entry, under the key `k`, is `bytes` long.
fn entry_of(bytes: usize) -> LibraryItem {
    let mut item = LibraryItem {
        org_id: String::new(),
        owner_id: String::new(),
        library_id: "users/1".parse().expect("a library"),
        item_key: "ABCD2345".parse().expect("an item key"),
        visibility: LibraryVisibility::Owner,
        title: Some("t".to_owned()),
        authors: None,
        year: None,
        doi: None,
        venue: None,
        citekey: None,
        dav_node_id: None,
        created_at: 0,
        updated_at: 0,
    };
    let (shortest, _) = written(&[item.clone()], usize::MAX);
    item.title = Some("t".repeat(1 + bytes - shortest.len()));
    item
}

/// The text of the first of `items` in `room` bytes, and how many they are.
fn written(items: &[LibraryItem], room: usize) -> (String, usize) {
    let key: Citekey = "k".parse().expect("a key");
    let mut writing = Writing::new(BibliographyFormat::BibTex, room);
    for item in items {
        assert_eq!(writing.push(&key, item), !writing.is_full());
    }
    let exported = writing.finish(items.len());
    (exported.written.text, exported.count)
}

/// What fills the room is written whole; an entry one byte past it is left out, and with it
/// what comes after, though it would fit.
#[test]
fn a_bibliography_is_cut_after_its_last_whole_entry() {
    let room = 1_500;
    let (whole, count) = written(&[entry_of(room)], room);
    assert_eq!((whole.len(), count), (room, 1));
    let past = [entry_of(room + 1), entry_of(400)];
    assert_eq!(written(&past, room), (String::new(), 0));

    let many = vec![entry_of(400); 5];
    let (text, count) = written(&many, room);
    assert_eq!(count, 3);
    assert_eq!(text, written(&many[..count], usize::MAX).0);
}

/// The items weighed at a time follow how many of them fit: no more than twice as many are
/// weighed as were read before, and one always is.
#[test]
fn as_many_items_are_weighed_as_there_was_room_for() {
    for (asked, kept, next) in [
        (FIRST_LOOK, FIRST_LOOK, 50),
        (MAX_LOOK, MAX_LOOK, MAX_LOOK),
        (MAX_LOOK, 1, 2),
        (2, 1, 2),
        (1, 0, 1),
    ] {
        assert_eq!(next_look(asked, kept), next, "{kept} of {asked}");
    }
}

//! The descriptions of the reasons of a diary, and of how many units, chapters, cards and
//! emoji there may be.

use crate::error::Reason;

/// The descriptions of the reasons of a diary: its one entry a day, and how many
/// entries and diaries there may be; and of how many units, chapters and emoji.
pub(super) fn describe_diary(reason: Reason) -> Option<&'static str> {
    Some(match reason {
        Reason::DayTaken => {
            "Status 409. The day of the diary has an entry, and a diary has one entry a day: \
             when an entry is restored from the trash to a day that was written anew since. \
             Nothing was changed. Deleting the entry of the day makes room for the one in \
             the trash. (Making the entry of a day that has one is no error: \
             `createDiaryEntry` answers with the entry there is. An archive that holds two \
             entries of one day is a bad request, as any archive that is wrong in itself.)"
        }
        Reason::TooManyEntries => {
            "Status 400. The diary would have more entries than a diary may, which `limit` \
             tells (40000; entries in the trash are not counted): when an entry is made, \
             restored or imported. Nothing was changed."
        }
        Reason::TooManyDiaries => {
            "Status 400. The space would have more diaries than a space may, which `limit` \
             tells (20; diaries in the trash are not counted): when a diary is made, restored \
             or imported. Nothing was changed."
        }
        Reason::TooManyUnits => {
            "Status 400. The course would have more units than a course may, which `limit` \
             tells (2000; units in the trash and chapters are not counted): when a unit is \
             made, restored or imported. Nothing was changed. Deleting units makes room."
        }
        Reason::TooManyCards => {
            "Status 400. The board would have more cards than a board may, which `limit` \
             tells (10000; templates and cards in the trash are not counted, sub-cards are): \
             when a card is made, copied, restored, imported, made from a template, or made \
             as the next card of one that repeats. Nothing was changed. Deleting cards makes \
             room; a template can still be made."
        }
        Reason::TooManyChapters => {
            "Status 400. The course would have more chapters than a course may, which `limit` \
             tells (200; chapters in the trash are not counted): when a chapter is made, \
             restored or imported. Nothing was changed. Deleting chapters makes room."
        }
        Reason::TooManyReactions => {
            "Status 400. The block has as many different emoji as a block may, which `limit` \
             tells (20): when a reaction adds one it has not (`addReaction`). Nothing changed."
        }
        _ => return None,
    })
}

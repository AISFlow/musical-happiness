//! Office hours: a member's booking page ([`BookingPage`]), the windows of the week it
//! offers slots in, and the slots booked through its public address.
//!
//! A page is of a board of an organization that people work in together, which is the
//! host's calendar: each booking becomes a card on it, due at the slot's start. Whoever
//! holds the page's address reads the slots it offers (times alone: nothing of the
//! board, its cards or anyone's diary) and books one ([`BookingClaim`]). A slot is
//! offered while it is in the future, within the days the page books ahead, on a step
//! of the page's slots within one of its windows, and overlaps no slot booked of the
//! host's pages.

mod slots;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::refusal::{RefusalReason, Refusals};
use crate::{Body, Card, CardPropertyDefinition, PropertyType};

pub use slots::{OpenSlot, offered_slots, offers};

/// The most characters of a page's title.
pub const BOOKING_TITLE_MAX_CHARS: usize = 200;
/// The most characters of a page's description.
pub const BOOKING_DESCRIPTION_MAX_CHARS: usize = 2000;
/// The most windows a page has.
pub const BOOKING_WINDOWS_MAX: usize = 28;
/// The shortest slot, in minutes.
pub const BOOKING_SLOT_MINUTES_MIN: u16 = 10;
/// The longest slot, in minutes.
pub const BOOKING_SLOT_MINUTES_MAX: u16 = 240;
/// The most days a page books ahead.
pub const BOOKING_DAYS_AHEAD_MAX: u16 = 60;
/// The most characters of a guest's name.
pub const BOOKING_NAME_MAX_CHARS: usize = 100;
/// The most characters of a guest's note.
pub const BOOKING_NOTE_MAX_CHARS: usize = 1000;
/// The most characters of an email address.
pub const BOOKING_EMAIL_MAX_CHARS: usize = 254;
/// The most slots one guest address holds of a page at once, booked and to come.
pub const BOOKING_PER_GUEST_MAX: u32 = 3;
/// What the store's refusal of a slot its page does not offer says
/// (`StoreError::InvalidInput`).
pub const SLOT_NOT_OFFERED: &str = "the page offers no slot that starts then";
/// The most pages a member has in an organization.
pub const BOOKING_PAGES_PER_HOST_MAX: u32 = 10;

/// A window of the week a page offers slots in, in the page's time zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookingWindow {
    /// The day of the week, 1 for Monday to 7 for Sunday.
    pub weekday: u8,
    /// When it opens, `HH:MM`.
    pub start: String,
    /// When it closes, `HH:MM`, after it opens on the same day.
    pub end: String,
}

impl BookingWindow {
    /// The minutes since midnight it opens and closes at; `None` unless both are
    /// `HH:MM` and it closes after it opens.
    #[must_use]
    pub fn minutes(&self) -> Option<(u16, u16)> {
        let start = minutes_of(&self.start)?;
        let end = minutes_of(&self.end)?;
        (start < end).then_some((start, end))
    }
}

/// The minutes since midnight of `HH:MM`, from `00:00` to `24:00`.
fn minutes_of(text: &str) -> Option<u16> {
    let (hours, minutes) = text.split_once(':')?;
    if hours.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let hours: u16 = hours.parse().ok()?;
    let minutes: u16 = minutes.parse().ok()?;
    let total = hours.checked_mul(60)?.checked_add(minutes)?;
    (minutes < 60 && total <= 24 * 60).then_some(total)
}

/// What a page is: what its host sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingPageSettings {
    /// The title its guests read.
    pub title: String,
    /// What its guests read under the title.
    #[serde(default)]
    pub description: String,
    /// The IANA time zone its windows are in (`Asia/Seoul`).
    pub time_zone: String,
    /// The windows of the week it offers slots in.
    pub windows: Vec<BookingWindow>,
    /// How long a slot is, in minutes.
    pub slot_minutes: u16,
    /// How many days ahead it books, today in its time zone among them.
    pub days_ahead: u16,
    /// Whether its address offers slots.
    pub enabled: bool,
}

impl BookingPageSettings {
    /// The zone of its time zone; `None` for a name the bundled database does not know.
    #[must_use]
    pub fn zone(&self) -> Option<jiff::tz::TimeZone> {
        jiff::tz::TimeZoneDatabase::bundled()
            .get(&self.time_zone)
            .ok()
    }

    /// Checks that it may be stored.
    ///
    /// # Errors
    ///
    /// Returns every member that is wrong.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::default();
        let title = self.title.trim();
        if title.is_empty() {
            refused.refuse("title", RefusalReason::Required, "a page has a title");
        } else if self.title.chars().count() > BOOKING_TITLE_MAX_CHARS {
            refused.refuse("title", RefusalReason::TooLong, "at most 200 characters");
        }
        if self.description.chars().count() > BOOKING_DESCRIPTION_MAX_CHARS {
            refused.refuse(
                "description",
                RefusalReason::TooLong,
                "at most 2000 characters",
            );
        }
        if has_control(&self.title, Lines::One) {
            refused.refuse(
                "title",
                RefusalReason::InvalidCharacters,
                "no control characters or line breaks",
            );
        }
        if has_control(&self.description, Lines::Many) {
            refused.refuse(
                "description",
                RefusalReason::InvalidCharacters,
                "no control characters",
            );
        }
        if self.zone().is_none() {
            refused.refuse("timeZone", RefusalReason::Invalid, "an IANA time zone");
        }
        if self.windows.len() > BOOKING_WINDOWS_MAX {
            refused.refuse("windows", RefusalReason::TooLong, "at most 28 windows");
        }
        for (at, window) in self.windows.iter().enumerate() {
            if !(1..=7).contains(&window.weekday) || window.minutes().is_none() {
                refused.refuse(
                    &format!("windows/{at}"),
                    RefusalReason::Invalid,
                    "a weekday from 1 to 7, and HH:MM that closes after it opens",
                );
            }
        }
        if !(BOOKING_SLOT_MINUTES_MIN..=BOOKING_SLOT_MINUTES_MAX).contains(&self.slot_minutes) {
            refused.refuse(
                "slotMinutes",
                RefusalReason::Invalid,
                "from 10 to 240 minutes",
            );
        }
        if !(1..=BOOKING_DAYS_AHEAD_MAX).contains(&self.days_ahead) {
            refused.refuse("daysAhead", RefusalReason::Invalid, "from 1 to 60 days");
        }
        refused.into_result()
    }
}

/// Whether a text is of one line or may break into more.
#[derive(Clone, Copy)]
enum Lines {
    One,
    Many,
}

/// Whether `text` holds a control character; line breaks and tabs are let through in
/// a text of [`Lines::Many`].
fn has_control(text: &str, lines: Lines) -> bool {
    text.chars().any(|c| {
        c.is_control() && !(matches!(lines, Lines::Many) && matches!(c, '\n' | '\r' | '\t'))
    })
}

/// A member's booking page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingPage {
    /// Its identifier.
    pub id: String,
    /// The board its bookings become cards on.
    pub board_id: String,
    /// The member whose office hours it books.
    pub host_id: String,
    /// The secret of its public address, `/book/{token}`: the host's alone.
    pub token: String,
    /// What it is.
    #[serde(flatten)]
    pub settings: BookingPageSettings,
    /// When it was made, in milliseconds since the Unix epoch.
    pub created_at: i64,
    /// When it was last changed, in milliseconds since the Unix epoch.
    pub updated_at: i64,
}

/// A change of a page: what is sent is set, the rest stays.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookingPagePatch {
    /// A new title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub title: Option<String>,
    /// A new description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub description: Option<String>,
    /// A new time zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub time_zone: Option<String>,
    /// New windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub windows: Option<Vec<BookingWindow>>,
    /// A new length of a slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub slot_minutes: Option<u16>,
    /// New days ahead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub days_ahead: Option<u16>,
    /// Whether it offers slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub enabled: Option<bool>,
}

impl BookingPagePatch {
    /// Applies it to `settings`.
    pub fn apply(self, settings: &mut BookingPageSettings) {
        let Self {
            title,
            description,
            time_zone,
            windows,
            slot_minutes,
            days_ahead,
            enabled,
        } = self;
        set(&mut settings.title, title);
        set(&mut settings.description, description);
        set(&mut settings.time_zone, time_zone);
        set(&mut settings.windows, windows);
        set(&mut settings.slot_minutes, slot_minutes);
        set(&mut settings.days_ahead, days_ahead);
        set(&mut settings.enabled, enabled);
    }
}

fn set<T>(field: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *field = value;
    }
}

/// Whether a booked slot still holds its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum BookingStatus {
    /// It holds its time.
    Booked,
    /// The host cancelled it: its time is free again.
    Cancelled,
}

impl BookingStatus {
    /// As it is stored.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Booked => "booked",
            Self::Cancelled => "cancelled",
        }
    }
}

/// A slot booked through a page, as its host reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookedSlot {
    /// Its identifier.
    pub id: String,
    /// The page it was booked through.
    pub page_id: String,
    /// When it starts, in milliseconds since the Unix epoch.
    pub slot_start: i64,
    /// When it ends, in milliseconds since the Unix epoch.
    pub slot_end: i64,
    /// The name the guest gave.
    pub guest_name: String,
    /// The address the guest gave, which the confirmation went to.
    pub guest_email: String,
    /// What the guest wrote.
    pub note: String,
    /// The card it became on the page's board; empty once that card is gone.
    pub card_id: String,
    /// Whether it still holds its time.
    pub status: BookingStatus,
    /// When it was booked, in milliseconds since the Unix epoch.
    pub created_at: i64,
}

/// A page as whoever holds its address reads it: what to book, and when. Nothing of the
/// board, its cards, its host's other pages or anyone's diary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublicBookingPage {
    /// Its title.
    pub title: String,
    /// Its description.
    pub description: String,
    /// The time zone its windows are in.
    pub time_zone: String,
    /// How long a slot is, in minutes.
    pub slot_minutes: u16,
    /// The slots it offers now, earliest first.
    pub slots: Vec<OpenSlot>,
}

/// A slot asked for through a page's address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BookingClaim {
    /// When the slot starts, in milliseconds since the Unix epoch, as the page offers it.
    pub slot_start: i64,
    /// The guest's name.
    pub name: String,
    /// The guest's address, which the confirmation goes to.
    pub email: String,
    /// What the guest writes to the host.
    #[serde(default)]
    pub note: String,
}

impl BookingClaim {
    /// Checks what the guest wrote.
    ///
    /// # Errors
    ///
    /// Returns every member that is wrong.
    pub fn validate(&self) -> Result<(), Refusals> {
        let mut refused = Refusals::default();
        let name = self.name.trim();
        if name.is_empty() {
            refused.refuse("name", RefusalReason::Required, "a name");
        } else if self.name.chars().count() > BOOKING_NAME_MAX_CHARS
            || has_control(name, Lines::One)
        {
            refused.refuse(
                "name",
                RefusalReason::Invalid,
                "at most 100 characters, one line",
            );
        }
        if self.email.len() > BOOKING_EMAIL_MAX_CHARS || !crate::is_email_valid(self.email.trim()) {
            refused.refuse("email", RefusalReason::InvalidFormat, "an email address");
        }
        if self.note.chars().count() > BOOKING_NOTE_MAX_CHARS
            || has_control(&self.note, Lines::Many)
        {
            refused.refuse("note", RefusalReason::Invalid, "at most 1000 characters");
        }
        refused.into_result()
    }
}

impl BookingClaim {
    /// The card the slot `slot` booked through the page titled `page_title` becomes:
    /// titled with the page and the guest's name, due at the slot's start where the board
    /// has a due date property (`due_property`; a range would be due at its end, and the
    /// host's calendar feed reads the slot's end from the booking), given to the host where it
    /// has a person property (`host`: the first, and the host's identifier), so that the
    /// host's calendar and today list show it, with the guest's address and note as its
    /// body.
    ///
    /// # Errors
    ///
    /// Returns what the body refuses, which a checked claim never is.
    pub fn card(
        &self,
        page_title: &str,
        due_property: Option<&str>,
        host: Option<(&CardPropertyDefinition, &str)>,
        slot: OpenSlot,
        made: Card,
    ) -> Result<Card, Refusals> {
        let mut card = made;
        if let Some((person, host_id)) = host {
            let value = match person.property_type {
                PropertyType::MultiPerson => json!([host_id]),
                _ => json!(host_id),
            };
            card.properties.insert(person.id.clone(), value);
        }
        card.title = crate::ellipsized(
            &format!("{} · {}", page_title.trim(), self.name.trim()),
            crate::BLOCK_TITLE_MAX_CHARS,
        );
        if let Some(due) = due_property {
            card.properties
                .insert(due.to_owned(), json!({"from": slot.start}));
        }
        let mut lines = vec![format!("{} <{}>", self.name.trim(), self.email.trim())];
        lines.extend(self.note.lines().map(str::to_owned));
        let paragraphs: Vec<Value> = lines
            .iter()
            .map(|line| match line.as_str() {
                "" => json!({"type": "paragraph"}),
                text => json!({"type": "paragraph", "content": [{"type": "text", "text": text}]}),
            })
            .collect();
        card.body =
            Body::parse(json!({"type": "doc", "content": paragraphs})).map_err(|error| {
                let mut refused = Refusals::default();
                refused.refuse("note", RefusalReason::Invalid, error.to_string());
                refused
            })?;
        Ok(card)
    }
}

/// What a guest is told of the slot they booked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BookingClaimed {
    /// When it starts, in milliseconds since the Unix epoch.
    pub slot_start: i64,
    /// When it ends, in milliseconds since the Unix epoch.
    pub slot_end: i64,
    /// The page's time zone.
    pub time_zone: String,
}

#[cfg(test)]
mod tests;

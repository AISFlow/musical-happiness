//! The confirmation to whoever booked a slot of office hours (`booking_confirmation`):
//! queued with the slot, and written as its turn comes while the slot is still booked.
//! It says the page's title and the slot's time in the page's time zone and in UTC; it
//! carries no address of the page, whose token its host may change, nor anything of the
//! board the booking became a card on.

use fvoci_store::ClaimedMail;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;

use crate::app::App;
use crate::app::language::Language;
use crate::app::mail::content::{Content, one_line};
use crate::app::mail::{Letter, Mailer, Written};
use crate::error::AppError;

/// The longest the title of a page may be in a message, in characters.
const TITLE_LONGEST: usize = 80;

/// The payload the store queues the message with (`booking_claim`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BookingMail {
    /// The slot booked.
    slot_id: String,
    /// The language of the screen it was booked from.
    language: String,
}

/// What a confirmation says of the slot.
struct Booked<'a> {
    /// The title of the page, on one line.
    title: &'a str,
    /// Its start and end, in the page's time zone.
    local: String,
    /// Its start, in UTC.
    utc: String,
}

impl App {
    /// Writes the confirmation `mail`: withdrawn once its slot is cancelled or its page
    /// is gone.
    pub(in crate::app::mail) async fn write_booking_confirmation(
        &self,
        mail: &ClaimedMail,
    ) -> Result<Written, AppError> {
        let Ok(fields) = Mailer::fields::<BookingMail>(&mail.payload) else {
            return Ok(Written::Unreadable);
        };
        let Some((slot, page)) = self.store().booked_slot_to_confirm(&fields.slot_id).await? else {
            return Ok(Written::Withdrawn);
        };
        if !slot.guest_email.eq_ignore_ascii_case(&mail.recipient) {
            return Ok(Written::Withdrawn);
        }
        let zone = page.zone().unwrap_or(TimeZone::UTC);
        let (Some(start), Some(end)) = (moment(slot.slot_start), moment(slot.slot_end)) else {
            return Ok(Written::Unreadable);
        };
        let title = one_line(&page.title, TITLE_LONGEST);
        let booked = Booked {
            title: &title,
            local: format!(
                "{} – {} ({})",
                zone.to_datetime(start).strftime("%Y-%m-%d %H:%M"),
                zone.to_datetime(end).strftime("%H:%M"),
                page.time_zone,
            ),
            utc: start.strftime("%Y-%m-%d %H:%M UTC").to_string(),
        };
        let language = Language::first_of([Language::written_in(&fields.language)]);
        let link = self.settings().server_url().at("/");
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: Content::booking_confirmation(&link, language, &booked),
            },
            None,
        ))
    }
}

/// The instant `millis` milliseconds after the Unix epoch, if it is one.
fn moment(millis: i64) -> Option<Timestamp> {
    Timestamp::from_millisecond(millis).ok()
}

impl Content {
    /// The confirmation that the slot `booked` is booked.
    fn booking_confirmation(link: &str, language: Language, booked: &Booked<'_>) -> Self {
        let Booked { title, local, utc } = booked;
        let (subject, intro, ending) = match language {
            Language::Korean => (
                format!("예약이 확정되었습니다: {title}"),
                format!("{title} 예약이 확정되었습니다. 시간: {local} ({utc})."),
                "시간을 바꾸거나 취소하려면 예약을 받은 분께 직접 연락해 주세요.",
            ),
            Language::English => (
                format!("Your booking is confirmed: {title}"),
                format!("Your booking of {title} is confirmed for {local} ({utc})."),
                "To change or cancel it, please contact your host directly.",
            ),
        };
        Self::letter(
            subject.clone(),
            Some(&subject),
            &intro,
            ending,
            link,
            language,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Booked, Content, Language};

    #[test]
    fn korean_booking_confirmation_does_not_repeat_utc() {
        let booked = Booked {
            title: "오피스 아워",
            local: "2026-03-05 14:00 – 14:20 (Asia/Seoul)".to_owned(),
            utc: "2026-03-05 05:00 UTC".to_owned(),
        };
        let content =
            Content::booking_confirmation("https://example.com/", Language::Korean, &booked);
        assert!(
            content.plain.contains("(2026-03-05 05:00 UTC)"),
            "{}",
            content.plain
        );
        assert!(
            !content.plain.contains("UTC 2026-03-05 05:00 UTC"),
            "{}",
            content.plain
        );
    }
}

//! The confirmation to whoever booked a slot of office hours (`booking_confirmation`):
//! queued with the slot, and written as its turn comes while the slot is still booked.
//! It says the page's title and the slot's time in the page's time zone and in UTC; it
//! carries no links at all, neither the booking page address (whose token its host may
//! change) nor the server root nor anything of the board the booking became a card on.

use fvoci_store::ClaimedMail;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;

use crate::app::App;
use crate::app::language::Language;
use crate::app::mail::content::{Card, Content, DetailRow, one_line};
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
pub(in crate::app::mail) struct Booked<'a> {
    /// The title of the page, on one line.
    pub(in crate::app::mail) title: &'a str,
    /// Its start and end, in the page's time zone.
    pub(in crate::app::mail) local: String,
    /// Its start, in UTC.
    pub(in crate::app::mail) utc: String,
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
        Ok(Written::Letter(
            Letter {
                to: mail.recipient.clone(),
                content: Content::booking_confirmation(language, &booked),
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
    /// The confirmation that the slot `booked` is booked, rendered with zero links.
    pub(in crate::app::mail) fn booking_confirmation(
        language: Language,
        booked: &Booked<'_>,
    ) -> Self {
        let title = one_line(booked.title, TITLE_LONGEST);
        let local = &booked.local;
        let utc = &booked.utc;
        let (subject, intro, ending, booking_label, time_label, utc_label) = match language {
            Language::Korean => (
                format!("예약이 확정되었습니다: {title}"),
                format!("{title} 예약이 확정되었습니다. 시간: {local} ({utc})."),
                "시간을 바꾸거나 취소하려면 예약을 받은 분께 직접 연락해 주세요.",
                "예약 항목",
                "예약 일시",
                "표준시(UTC)",
            ),
            Language::English => (
                format!("Your booking is confirmed: {title}"),
                format!("Your booking of {title} is confirmed for {local} ({utc})."),
                "To change or cancel it, please contact your host directly.",
                "Booking",
                "Time",
                "UTC",
            ),
        };
        let details = [
            DetailRow {
                label: booking_label,
                value: &title,
            },
            DetailRow {
                label: time_label,
                value: local,
            },
            DetailRow {
                label: utc_label,
                value: utc,
            },
        ];
        Self::card(Card {
            language,
            subject: subject.clone(),
            heading: &subject,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &details,
            action: None,
            ending: Some(ending),
            plain_lead: Some(&subject),
        })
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
        let content = Content::booking_confirmation(Language::Korean, &booked);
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

    #[test]
    fn booking_confirmation_has_zero_links_and_escapes_title_in_both_languages() {
        let booked = Booked {
            title: "<b>Office & Hours</b> 'Q&A'\r\nLine2",
            local: "2026-03-05 14:00 – 14:20 (Asia/Seoul)".to_owned(),
            utc: "2026-03-05 05:00 UTC".to_owned(),
        };
        for language in [Language::Korean, Language::English] {
            let content = Content::booking_confirmation(language, &booked);
            assert!(
                !content.plain.contains("http"),
                "guest booking confirmation must carry no links in plain text: {}",
                content.plain
            );
            assert!(
                !content.html.contains("<a "),
                "guest booking confirmation must carry no anchors in HTML: {}",
                content.html
            );
            assert!(
                !content.subject.contains(['\r', '\n']),
                "subject must stay one line: {:?}",
                content.subject
            );
            assert!(
                content
                    .html
                    .contains("&lt;b&gt;Office &amp; Hours&lt;/b&gt; &#39;Q&amp;A&#39; Line2"),
                "{}",
                content.html
            );
            assert!(!content.html.contains("<b>"), "{}", content.html);
            assert!(!content.html.contains("&apos;"), "{}", content.html);
        }
    }
}

//! Due-date reminder mail template for assigned cards.

use fvoci_model::DueReminderKind;

use super::{Action, Card, Content, DetailRow, PLACE_LONGEST, one_line};
use crate::app::language::Language;

/// Fields rendered in a due-date reminder email.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DueReminderMail<'a> {
    /// Card title (sanitized before formatting).
    pub(crate) card_title: &'a str,
    /// Board title (sanitized before formatting; omitted when empty).
    pub(crate) board_title: &'a str,
    /// Recipient's local calendar due date (`YYYY-MM-DD`).
    pub(crate) due_date: &'a str,
    /// Reminder stage (`day_before` or `due_day`).
    pub(crate) kind: DueReminderKind,
}

impl Content {
    /// A reminder email for an incomplete assigned card due tomorrow (`D-1`) or today
    /// (`D-0`) in a shared organization. Every user-authored title is normalized to one
    /// plain line and HTML-escaped.
    pub(crate) fn due_reminder(
        link: &str,
        language: Language,
        reminder: &DueReminderMail<'_>,
    ) -> Self {
        let title = match (one_line(reminder.card_title, PLACE_LONGEST), language) {
            (title, _) if !title.is_empty() => title,
            (_, Language::Korean) => "제목 없음".to_owned(),
            (_, Language::English) => "Untitled".to_owned(),
        };
        let board = one_line(reminder.board_title, PLACE_LONGEST);
        let due_date = one_line(reminder.due_date, 32);
        let (subject, intro, ending) = match (language, reminder.kind) {
            (Language::Korean, DueReminderKind::DayBefore) => (
                format!("내일 마감: {title}"),
                if board.is_empty() {
                    format!("담당 카드 “{title}”의 마감일({due_date})이 내일입니다.")
                } else {
                    format!("보드 “{board}”의 담당 카드 “{title}” 마감일({due_date})이 내일입니다.")
                },
                "카드에서 진행 상태를 확인해 주세요. 계정 알림 설정에서 마감 알림을 끌 수 있습니다.",
            ),
            (Language::Korean, DueReminderKind::DueDay) => (
                format!("오늘 마감: {title}"),
                if board.is_empty() {
                    format!("담당 카드 “{title}”의 마감일({due_date})이 오늘입니다.")
                } else {
                    format!("보드 “{board}”의 담당 카드 “{title}” 마감일({due_date})이 오늘입니다.")
                },
                "카드에서 진행 상태를 확인해 주세요. 계정 알림 설정에서 마감 알림을 끌 수 있습니다.",
            ),
            (Language::English, DueReminderKind::DayBefore) => (
                format!("Due tomorrow: {title}"),
                if board.is_empty() {
                    format!("Your assigned card “{title}” is due tomorrow ({due_date}).")
                } else {
                    format!(
                        "Your assigned card “{title}” on board “{board}” is due tomorrow ({due_date})."
                    )
                },
                "Open the card to check its status. You can turn off due reminders in your notification settings.",
            ),
            (Language::English, DueReminderKind::DueDay) => (
                format!("Due today: {title}"),
                if board.is_empty() {
                    format!("Your assigned card “{title}” is due today ({due_date}).")
                } else {
                    format!(
                        "Your assigned card “{title}” on board “{board}” is due today ({due_date})."
                    )
                },
                "Open the card to check its status. You can turn off due reminders in your notification settings.",
            ),
        };
        let (card_label, board_label, due_label, button) = match language {
            Language::Korean => ("카드", "보드", "마감일", "카드 열기"),
            Language::English => ("Card", "Board", "Due date", "Open card"),
        };
        let mut details = Vec::with_capacity(3);
        details.push(DetailRow {
            label: card_label,
            value: &title,
        });
        if !board.is_empty() {
            details.push(DetailRow {
                label: board_label,
                value: &board,
            });
        }
        details.push(DetailRow {
            label: due_label,
            value: &due_date,
        });
        Self::card(Card {
            language,
            subject: subject.clone(),
            heading: &subject,
            preheader: &intro,
            paragraphs: &[&intro],
            details: &details,
            action: Some(Action {
                label: button,
                url: link,
            }),
            ending: Some(ending),
            plain_lead: Some(&subject),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_reminder_messages_cover_both_languages_kinds_and_escape_markup() {
        let link = "https://example.test/w/ws-1/boards/b-1/-/c-1";
        for (language, kind, expected_prefix) in [
            (Language::Korean, DueReminderKind::DayBefore, "내일 마감:"),
            (Language::Korean, DueReminderKind::DueDay, "오늘 마감:"),
            (
                Language::English,
                DueReminderKind::DayBefore,
                "Due tomorrow:",
            ),
            (Language::English, DueReminderKind::DueDay, "Due today:"),
        ] {
            let content = Content::due_reminder(
                link,
                language,
                &DueReminderMail {
                    card_title: "<b>Ship\r\nRelease</b>",
                    board_title: "R&D <Sprint>",
                    due_date: "2026-05-10",
                    kind,
                },
            );
            assert!(
                content.subject.starts_with(expected_prefix),
                "{}",
                content.subject
            );
            assert!(
                !content.subject.contains('\r') && !content.subject.contains('\n'),
                "subject must be one line: {:?}",
                content.subject
            );
            assert!(content.plain.contains(link), "{}", content.plain);
            assert!(content.plain.contains("2026-05-10"), "{}", content.plain);
            assert!(!content.html.contains("<b>"), "{}", content.html);
            assert!(
                content.html.contains("&lt;b&gt;Ship Release&lt;/b&gt;"),
                "{}",
                content.html
            );
            assert!(
                content.html.contains("R&amp;D &lt;Sprint&gt;"),
                "{}",
                content.html
            );
        }
    }
}

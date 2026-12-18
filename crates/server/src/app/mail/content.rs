//! Plain-text and HTML messages containing only public links and human-facing text.

mod account;
mod due_reminder;
mod invitation;
pub(super) mod layout;
#[cfg(test)]
mod tests;

pub(crate) use due_reminder::DueReminderMail;
pub(crate) use invitation::{Invited, Place};
pub(super) use layout::{Action, Card, DetailRow};

use fvoci_model::is_invisible_or_control;

use crate::app::language::Language;

/// The longest the name of an organization or a board may be in a message, in characters.
pub(super) const PLACE_LONGEST: usize = 60;

/// The text of one message, in one language.
pub(crate) struct Content {
    pub(crate) subject: String,
    pub(crate) plain: String,
    pub(crate) html: String,
    pub(crate) language: Language,
}

impl Content {
    /// Builds one branded FVOCI email message from its structured card fields.
    pub(super) fn card(card: Card<'_>) -> Self {
        layout::render_card(card)
    }

    /// Inserts a trailing HTML footer block inside the branded card container.
    pub(super) fn append_html_footer(&mut self, footer_html: &str) {
        self.html = layout::insert_html_footer(&self.html, footer_html);
    }
}

/// Collapses whitespace/control characters into single spaces and ellipsizes to `longest`.
pub(super) fn one_line(name: &str, longest: usize) -> String {
    let mut line = String::with_capacity(name.len().min(longest * 4));
    let mut spaced = true;
    for c in name.chars() {
        if c.is_whitespace() || c.is_control() {
            if !spaced {
                line.push(' ');
                spaced = true;
            }
        } else if !is_invisible_or_control(c) {
            line.push(c);
            spaced = false;
        }
    }
    let line = line.trim_end();
    if line.chars().count() <= longest {
        return line.to_owned();
    }
    let kept: String = line.chars().take(longest.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// `text` as HTML text or a quoted attribute's value: `& < > "` written as quick-xml
/// writes them, and `'` as `&#39;` where it writes `&apos;`, which HTML 4 lacks and mail
/// readers that render as it did (Outlook's Word engine) show as written. Every `&` it
/// writes starts an escape, so only its own `&apos;` is rewritten.
pub(super) fn escape(text: &str) -> String {
    quick_xml::escape::escape(text).replace("&apos;", "&#39;")
}

/// Words a pre-signup or invitation message does not use: until someone has signed up
/// and works with others, the product does not name the workspace (the organization it may).
#[cfg(test)]
const UNSAID: [&str; 2] = ["workspace", "워크스페이스"];

//! The MIME text of a message, as SMTP carries it and SES's raw sending takes it.

use mail_builder::MessageBuilder;
use mail_builder::headers::raw::Raw;

use super::outbound::{Outgoing, SENDER_NAME};

/// The MIME text of `message`: its plain text and HTML, its language, and a Message-ID
/// of the sender's domain.
///
/// # Errors
/// Returns what the builder refuses.
pub(super) fn message(message: &Outgoing) -> anyhow::Result<Vec<u8>> {
    let message_id = format!(
        "{}@{}",
        crate::auth::secret::new_secret(),
        message.from.domain()
    );
    Ok(MessageBuilder::new()
        .from((SENDER_NAME, message.from.as_str()))
        .to(message.to.as_str())
        .message_id(message_id)
        .header("Content-Language", Raw::new(message.language.tag()))
        .subject(message.subject.as_str())
        .text_body(message.plain.as_str())
        .html_body(message.html.as_str())
        .write_to_vec()?)
}

#[cfg(test)]
mod tests {
    use mail_parser::MessageParser;

    use super::*;
    use crate::app::language::Language;

    #[test]
    fn from_header_carries_fvoci_display_name_and_address() {
        let outgoing = Outgoing {
            from: "sender@example.test".parse().expect("sender mailbox"),
            to: "recipient@example.test".parse().expect("recipient mailbox"),
            subject: "FVOCI test".to_owned(),
            plain: "Hello".to_owned(),
            html: "<!doctype html><html lang=\"en\"><body>Hello</body></html>".to_owned(),
            language: Language::English,
        };
        let raw = message(&outgoing).expect("MIME message");
        let text = String::from_utf8(raw.clone()).expect("UTF-8 MIME");
        assert!(
            text.lines().any(|line| line.starts_with("From:")
                && line.contains("FVOCI")
                && line.contains("sender@example.test")),
            "From header must carry FVOCI display name and address: {text}"
        );
        let parsed = MessageParser::default().parse(&raw).expect("parsed MIME");
        let from = parsed
            .from()
            .and_then(|list| list.first())
            .expect("parsed From address");
        assert_eq!(from.name(), Some(SENDER_NAME));
        assert_eq!(from.address(), Some("sender@example.test"));
    }
}

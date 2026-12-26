//! Branded light/dark HTML and plain-text email layout shared across all FVOCI mail kinds.

use std::fmt::Write as _;

use super::{Content, escape};
use crate::app::language::Language;

/// What closes the card and the document. A trailing legal footer (such as PIPA Art. 20)
/// goes right before it, inside the card.
const CARD_END: &str = "</td></tr></table></td></tr></table></body></html>";

/// The attributes of a body paragraph (`<p>`).
pub(in crate::app::mail) const BODY_ATTRS: &str = "class=\"fv-body\" \
    style=\"margin:0 0 14px;font-size:15px;line-height:1.65;color:#334155;\"";

/// Shared dark-mode and base typography CSS injected into every HTML email `<head>`.
const STYLE: &str = "\
:root{color-scheme:light dark;supported-color-schemes:light dark;}\
hr{border:0;border-top:1px solid #E2E8F0;margin:20px 0;}\
@media (prefers-color-scheme: dark){\
.fv-bg{background-color:#0F1629 !important;}\
.fv-card{background-color:#161F38 !important;border-color:#283558 !important;}\
.fv-brand,.fv-h1,.fv-val{color:#F8FAFC !important;}\
.fv-body{color:#E2E8F0 !important;}\
.fv-meta{background-color:#1D2947 !important;border-color:#2D3D66 !important;}\
.fv-muted,.fv-label,.fv-foot{color:#94A3B8 !important;}\
.fv-btn{background-color:#F8FAFC !important;color:#161F38 !important;border-color:#F8FAFC !important;}\
.fv-link{color:#CBD5E1 !important;}\
hr{border-top-color:#283558 !important;}\
}";

/// System font stack and wrapping policy applied on the 560px card container.
const CARD_FONT: &str = "\
padding:28px 28px 24px;\
font-family:-apple-system,BlinkMacSystemFont,'Apple SD Gothic Neo','Pretendard','Malgun Gothic','Segoe UI',Roboto,Helvetica,Arial,sans-serif;\
word-break:keep-all;overflow-wrap:anywhere;";

/// The rank of a heading in a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::app::mail) enum Heading {
    /// The one heading of the message (`<h1>`).
    Title,
    /// The heading of a later part of it (`<h2>`), such as the notice in another language.
    Part,
}

/// Primary call-to-action button and copy-paste fallback URL rendered in an email card.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::mail) struct Action<'a> {
    pub(in crate::app::mail) label: &'a str,
    pub(in crate::app::mail) url: &'a str,
}

/// One labeled metadata row inside a card's summary box.
#[derive(Debug, Clone, Copy)]
pub(in crate::app::mail) struct DetailRow<'a> {
    pub(in crate::app::mail) label: &'a str,
    pub(in crate::app::mail) value: &'a str,
}

/// Structured content for one branded FVOCI email card.
#[derive(Debug, Clone)]
pub(in crate::app::mail) struct Card<'a> {
    pub(in crate::app::mail) language: Language,
    pub(in crate::app::mail) subject: String,
    pub(in crate::app::mail) heading: &'a str,
    pub(in crate::app::mail) preheader: &'a str,
    pub(in crate::app::mail) paragraphs: &'a [&'a str],
    pub(in crate::app::mail) details: &'a [DetailRow<'a>],
    pub(in crate::app::mail) action: Option<Action<'a>>,
    pub(in crate::app::mail) ending: Option<&'a str>,
    pub(in crate::app::mail) plain_lead: Option<&'a str>,
}

/// Renders a structured [`Card`] into paired plain-text and light/dark branded HTML [`Content`].
pub(in crate::app::mail) fn render_card(card: Card<'_>) -> Content {
    let mut inner = String::with_capacity(1024);
    inner.push_str(&heading(Heading::Title, card.heading));
    for paragraph in card.paragraphs {
        inner.push_str(&body_paragraph(paragraph));
    }
    if !card.details.is_empty() {
        inner.push_str(&details_table(card.details));
    }
    if let Some(action) = card.action {
        inner.push_str(&action_block(action, card.language));
    }
    if let Some(ending) = card.ending {
        let _ = write!(
            inner,
            "<p class=\"fv-muted\" style=\"margin:16px 0 0;font-size:13px;line-height:1.6;\
             color:#64748B;\">{}</p>",
            escape(ending)
        );
    }
    let html = document_shell(card.language, &card.subject, card.preheader, &inner);
    let plain = render_card_plain(&card);
    Content {
        subject: card.subject,
        plain,
        html,
        language: card.language,
    }
}

/// Wraps pre-rendered inner HTML (such as a multi-section privacy notice) in the branded FVOCI shell.
pub(in crate::app::mail) fn document_shell(
    language: Language,
    subject: &str,
    preheader: &str,
    inner_html: &str,
) -> String {
    let tag = language.tag();
    let title = escape(subject);
    let preview = escape(preheader);
    format!(
        "<!doctype html><html lang=\"{tag}\"><head>\
         <meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <meta name=\"supported-color-schemes\" content=\"light dark\">\
         <title>{title}</title>\
         <style>{STYLE}</style>\
         </head><body class=\"fv-bg\" style=\"margin:0;padding:0;background-color:#F9FAFC;\
         -webkit-text-size-adjust:100%;\">\
         <div style=\"display:none;max-height:0;overflow:hidden;mso-hide:all\" \
         aria-hidden=\"true\">{preview}</div>\
         <table role=\"presentation\" class=\"fv-bg\" width=\"100%\" cellpadding=\"0\" \
         cellspacing=\"0\" bgcolor=\"#F9FAFC\" style=\"width:100%;border-collapse:collapse;\
         background-color:#F9FAFC;\"><tr><td align=\"center\" style=\"padding:28px 16px;\">\
         <table role=\"presentation\" class=\"fv-card\" width=\"100%\" cellpadding=\"0\" \
         cellspacing=\"0\" bgcolor=\"#FFFFFF\" style=\"width:100%;max-width:560px;\
         border-collapse:separate;background-color:#FFFFFF;border:1px solid #E2E8F0;\
         border-radius:14px;\"><tr><td style=\"{CARD_FONT}\">\
         <div class=\"fv-brand\" translate=\"no\" style=\"font-size:13px;font-weight:700;\
         letter-spacing:0.08em;color:#161F38;\">FVOCI</div>\
         {inner_html}{CARD_END}"
    )
}

/// Puts `footer_html` at the end of the card of `html`, after an `<hr>` divider.
///
/// # Panics
///
/// Panics if `html` is not a document of [`document_shell`], which writes every message.
pub(in crate::app::mail) fn insert_html_footer(html: &str, footer_html: &str) -> String {
    let open = html
        .strip_suffix(CARD_END)
        .expect("every message is a document_shell, which ends in CARD_END");
    format!(
        "{open}<div class=\"fv-foot\" style=\"margin-top:20px;font-size:12px;line-height:1.6;\
         color:#64748B;\"><hr>{footer_html}</div>{CARD_END}"
    )
}

/// Renders a heading of `rank` with `.fv-h1` light/dark typography styling.
pub(in crate::app::mail) fn heading(rank: Heading, text: &str) -> String {
    let (tag, size) = match rank {
        Heading::Title => ("h1", "margin:12px 0 12px;font-size:20px;"),
        Heading::Part => ("h2", "margin:16px 0 12px;font-size:18px;"),
    };
    format!(
        "<{tag} class=\"fv-h1\" style=\"{size}line-height:1.4;font-weight:600;\
         color:#0F172A;\">{}</{tag}>",
        escape(text)
    )
}

/// Renders one body paragraph with `.fv-body` light/dark typography styling.
fn body_paragraph(text: &str) -> String {
    format!("<p {BODY_ATTRS}>{}</p>", escape(text))
}

/// Renders `url` as a link that shows the whole address, wherever it has to break.
pub(in crate::app::mail) fn shown_link(url: &str) -> String {
    let safe = escape(url);
    format!(
        "<a class=\"fv-link\" href=\"{safe}\" \
         style=\"color:#161F38;word-break:break-all;\">{safe}</a>"
    )
}

/// Renders a structured metadata table box inside the email card.
fn details_table(rows: &[DetailRow<'_>]) -> String {
    let mut table = String::from(
        "<table role=\"presentation\" class=\"fv-meta\" width=\"100%\" cellpadding=\"0\" \
         cellspacing=\"0\" style=\"width:100%;border-collapse:separate;background-color:#F8FAFC;\
         border:1px solid #E2E8F0;border-radius:10px;margin:0 0 18px;\">",
    );
    let last = rows.len().saturating_sub(1);
    for (index, row) in rows.iter().enumerate() {
        let top = if index == 0 { 12 } else { 6 };
        let bottom = if index == last { 12 } else { 6 };
        let pad = format!("{top}px 14px {bottom}px");
        let _ = write!(
            table,
            "<tr><td class=\"fv-label\" style=\"width:32%;vertical-align:top;padding:{pad};\
             font-size:13px;line-height:1.5;color:#64748B;\">{}</td>\
             <td class=\"fv-val\" style=\"vertical-align:top;padding:{pad};font-size:14px;\
             line-height:1.5;font-weight:600;color:#0F172A;\">{}</td></tr>",
            escape(row.label),
            escape(row.value)
        );
    }
    table.push_str("</table>");
    table
}

/// Renders the primary Brand Navy CTA button and the muted copy-paste fallback link below it.
fn action_block(action: Action<'_>, language: Language) -> String {
    let safe_url = escape(action.url);
    let fallback_hint = match language {
        Language::Korean => {
            "버튼이 열리지 않으면 아래 주소를 복사해 브라우저 주소창에 붙여넣어 주세요."
        }
        Language::English => {
            "If the button does not open, copy and paste this link into your browser:"
        }
    };
    format!(
        "<p style=\"margin:18px 0 14px;\"><a class=\"fv-btn\" href=\"{safe_url}\" \
         style=\"display:inline-block;background-color:#161F38;color:#FFFFFF;font-size:15px;\
         font-weight:600;line-height:20px;padding:12px 22px;border-radius:10px;\
         text-decoration:none;border:1px solid #161F38;\">{}</a></p>\
         <p class=\"fv-muted\" style=\"margin:0 0 16px;font-size:12px;line-height:1.6;\
         color:#64748B;\">{fallback_hint}<br>{}</p>",
        escape(action.label),
        shown_link(action.url)
    )
}

/// Renders the plain-text counterpart of `card` with any CTA URL on its own standalone line.
fn render_card_plain(card: &Card<'_>) -> String {
    let mut sections: Vec<String> = Vec::new();
    if let Some(lead) = card.plain_lead {
        sections.push(lead.to_owned());
    }
    for paragraph in card.paragraphs {
        sections.push((*paragraph).to_owned());
    }
    if !card.details.is_empty() {
        let lines: Vec<String> = card
            .details
            .iter()
            .map(|row| format!("{}: {}", row.label, row.value))
            .collect();
        sections.push(lines.join("\n"));
    }
    if let Some(action) = card.action {
        sections.push(action.url.to_owned());
    }
    if let Some(ending) = card.ending {
        sections.push(ending.to_owned());
    }
    let mut plain = sections.join("\n\n");
    plain.push('\n');
    plain
}

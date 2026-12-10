//! Printable/downloadable HTML verification receipt renderer for ELN revision seals.

use std::collections::HashMap;

use fvoci_model::ContainerKind;
use fvoci_model::wiki_seal::{
    SealSignOff, SealTimeError, SealVerification, SealedAttachment, format_sealed_at_rfc3339,
};

use crate::app::language::Language;

/// What a receipt names besides the verification: the titles of the wiki/journal and
/// page/entry, and the organization whose identifier the digest frames.
pub(super) struct ReceiptPlace<'a> {
    pub(super) org_id: &'a str,
    pub(super) container_kind: ContainerKind,
    pub(super) wiki_title: &'a str,
    pub(super) page_title: &'a str,
}

/// The receipt of `v` as a self-contained HTML page, every dynamic value escaped.
///
/// # Errors
///
/// Returns [`SealTimeError`] if a counter-sign's time cannot be written as RFC3339.
pub(super) fn render_seal_receipt_html(
    place: &ReceiptPlace<'_>,
    v: &SealVerification,
    names: &HashMap<String, String>,
    language: Language,
) -> Result<String, SealTimeError> {
    let ko = language == Language::Korean;
    let title = if ko {
        "연구노트 시점 봉인 검증서 (ELN Verification Receipt)"
    } else {
        "ELN Revision Seal Verification Receipt"
    };
    let status = match (v.verified, ko) {
        (true, true) => "검증 완료 (VERIFIED)",
        (true, false) => "VERIFIED",
        (false, true) => "검증 실패 (MISMATCH)",
        (false, false) => "VERIFICATION FAILED",
    };
    let status_color = if v.verified { "#15803d" } else { "#b91c1c" };
    let author_name = names
        .get(&v.seal.sealed_by)
        .map_or(v.seal.sealed_by.as_str(), String::as_str);
    let signoff_rows = render_signoff_html(&v.seal.sign_offs, names, language)?;
    let att_list = render_attachments_html(&v.seal.attachments, language);
    let computed = v.computed_sha256.as_deref().unwrap_or("N/A");
    let signoff_heading = if ko {
        "점검자 확인 (Reviewer / PI Counter-Sign)"
    } else {
        "Reviewer / PI Counter-Sign"
    };
    let (container_label, item_label) = if place.container_kind == ContainerKind::Journal {
        ("Journal", "Entry")
    } else {
        ("Wiki", "Page")
    };
    Ok(format!(
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\"/><title>{}</title>\
         <style>body{{font-family:system-ui,sans-serif;max-width:760px;margin:2rem auto;padding:0 1rem;color:#111}}\
         .badge{{display:inline-block;padding:.25rem .75rem;border-radius:999px;color:#fff;font-weight:600;background:{}}}\
         table{{width:100%;border-collapse:collapse;margin:1rem 0}}th,td{{text-align:left;padding:.5rem;border-bottom:1px solid #e5e7eb;vertical-align:top}}\
         code{{font-family:ui-monospace,monospace;font-size:.875rem;word-break:break-all}}</style></head>\
         <body><h1>{}</h1><p><span class=\"badge\">{}</span></p>\
         <table>\
         <tr><th>Organization</th><td><code>{}</code></td></tr>\
         <tr><th>{}</th><td>{} (<code>{}</code>)</td></tr>\
         <tr><th>{}</th><td>{} (<code>{}</code>, v{})</td></tr>\
         <tr><th>Seal ID</th><td><code>{}</code></td></tr>\
         <tr><th>Algorithm / Spec</th><td>{} / {}</td></tr>\
         <tr><th>Expected SHA-256</th><td><code>{}</code></td></tr>\
         <tr><th>Computed SHA-256</th><td><code>{}</code></td></tr>\
         <tr><th>Sealed At (UTC)</th><td><code>{}</code></td></tr>\
         <tr><th>Author</th><td>{} (<code>{}</code>)</td></tr>\
         <tr><th>Note</th><td>{}</td></tr>\
         <tr><th>Attachments ({})</th><td>{}</td></tr>\
         </table><h2>{}</h2>{signoff_rows}</body></html>",
        if ko { "ko" } else { "en" },
        escape_html(title),
        status_color,
        escape_html(title),
        escape_html(status),
        escape_html(place.org_id),
        container_label,
        escape_html(place.wiki_title),
        escape_html(&v.seal.wiki_id),
        item_label,
        escape_html(place.page_title),
        escape_html(&v.seal.page_id),
        v.seal.version,
        escape_html(&v.seal.id),
        escape_html(&v.digest_algorithm),
        escape_html(&v.digest_version),
        escape_html(&v.expected_sha256),
        escape_html(computed),
        escape_html(&v.sealed_at_rfc3339),
        escape_html(author_name),
        escape_html(&v.seal.sealed_by),
        escape_html(&v.seal.note),
        v.attachment_count,
        att_list,
        signoff_heading,
    ))
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_attachments_html(attachments: &[SealedAttachment], language: Language) -> String {
    if attachments.is_empty() {
        return if language == Language::Korean {
            "없음"
        } else {
            "None"
        }
        .to_owned();
    }
    attachments
        .iter()
        .map(|a| {
            format!(
                "{} v{} <code>{}</code>",
                escape_html(&a.name),
                a.file_version,
                escape_html(&a.sha256)
            )
        })
        .collect::<Vec<_>>()
        .join("<br/>")
}

fn render_signoff_html(
    sign_offs: &[SealSignOff],
    names: &HashMap<String, String>,
    language: Language,
) -> Result<String, SealTimeError> {
    let ko = language == Language::Korean;
    if sign_offs.is_empty() {
        return Ok(if ko {
            "<p>점검자 확인 기록 없음</p>".to_owned()
        } else {
            "<p>No reviewer/PI counter-sign recorded yet.</p>".to_owned()
        });
    }
    let rows = sign_offs
        .iter()
        .map(|s| {
            let reviewer = names
                .get(&s.reviewer_id)
                .map_or(s.reviewer_id.as_str(), String::as_str);
            let ts = format_sealed_at_rfc3339(s.signed_at)?;
            let note = if s.note.is_empty() {
                String::new()
            } else {
                format!("— {}", escape_html(&s.note))
            };
            Ok(format!(
                "<li><strong>{}</strong> (<code>{}</code>) — {} {note}</li>",
                escape_html(reviewer),
                escape_html(&s.reviewer_id),
                escape_html(&ts),
            ))
        })
        .collect::<Result<String, SealTimeError>>()?;
    Ok(format!("<ul>{rows}</ul>"))
}

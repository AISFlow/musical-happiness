//! The bibliography the export tool answers with, held to its bound.

use super::{BibliographyFormat, MAX_EXPORT_TEXT_BYTES, within_answer};

/// A BibTeX entry `bytes` long.
fn entry(bytes: usize) -> String {
    let (head, tail) = ("@article{k,\n  title = {", "}\n}\n\n");
    format!(
        "{head}{}{tail}",
        "t".repeat(bytes - head.len() - tail.len())
    )
}

/// A bibliography of 64 KiB is answered whole; one past that is cut after its last whole
/// entry within them, and says so.
#[test]
fn a_bibliography_past_the_most_answered_is_cut_after_its_last_whole_entry() {
    let whole = entry(MAX_EXPORT_TEXT_BYTES);
    let answered = within_answer(whole.clone(), BibliographyFormat::BibTex);
    assert_eq!(answered, (whole, 1, false));

    let one_past = entry(MAX_EXPORT_TEXT_BYTES + 1);
    let answered = within_answer(one_past, BibliographyFormat::BibTex);
    assert_eq!(answered, (String::new(), 0, true));

    let text = entry(1_000).repeat(70);
    let (kept, count, cut) = within_answer(text, BibliographyFormat::BibTex);
    assert!(cut);
    assert_eq!(count, MAX_EXPORT_TEXT_BYTES / 1_000);
    assert_eq!(kept, entry(1_000).repeat(count));
}

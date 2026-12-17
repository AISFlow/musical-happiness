//! A page, card or unit an export of Markdown files holds, linked from a body: in
//! Markdown's way (`[title](<path.md>)`), or in a vault of notes by its path in a link by
//! title (`[[folder/name|title]]`), which such a vault finds a note by whatever its own
//! folder is called.

use super::{ExportedRef, Line, Within, escape};

impl ExportedRef<'_> {
    /// The link to what the export holds at `to`, called `title`, from a run of `within`:
    /// by title where the export is a vault's ([`super::ExportPlaces::wiki_links`]) and
    /// the path is one a link by title holds; else, and in a toggle's summary (HTML,
    /// which no vault reads a link by title in), in Markdown.
    pub(super) fn block_link(&self, to: &[String], title: &str, within: Within) -> String {
        if self.places.wiki_links
            && within != Within::Summary
            && let Some(link) = wiki_link(to, title, within)
        {
            return link;
        }
        let link = if within == Within::Summary {
            self.link_in_summary(to)
        } else {
            self.link(to)
        };
        format!("[{}]({link})", escape(title, Line::Inside, within))
    }

    /// Live-vault round-trip wikilink (`[[path|title]]`) when `wiki_links` is enabled
    /// outside toggle summaries and the path is representable; `None` falls back to `[[id]]`.
    pub(super) fn live_vault_link(
        &self,
        to: &[String],
        title: &str,
        within: Within,
    ) -> Option<String> {
        if !self.places.wiki_links || within == Within::Summary {
            return None;
        }
        wiki_link(to, title, within)
    }
}

/// `[[path|title]]`: the path from the export's own folder, without `.md`, and the title
/// where it is not the file's name, on one line and without what would end the link. A
/// path with a letter a link by title reads otherwise (`[`, `]`, `|`, `#`, `^`) has none.
fn wiki_link(to: &[String], title: &str, within: Within) -> Option<String> {
    let (_, inside) = to.split_first()?;
    let path = inside.join("/");
    let target = path.strip_suffix(".md").unwrap_or(&path);
    if target.is_empty() || target.contains(['[', ']', '|', '#', '^', '\n', '\r']) {
        return None;
    }
    let shown: String = title
        .chars()
        .map(|letter| match letter {
            '[' | ']' | '|' => ' ',
            letter if letter.is_control() => ' ',
            letter => letter,
        })
        .collect();
    let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = target.rsplit('/').next().unwrap_or(target);
    if shown.is_empty() || shown == name {
        return Some(format!("[[{target}]]"));
    }
    // In a table a `|` ends the cell unless it is escaped, which a vault reads as the bar.
    let bar = if within == Within::Cell { "\\|" } else { "|" };
    Some(format!("[[{target}{bar}{shown}]]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn a_vault_link_names_the_path_below_the_export_folder() {
        let to = path(&["Wiki", "Plan", "Goals.md"]);
        assert_eq!(
            wiki_link(&to, "Goals", Within::Paragraph).as_deref(),
            Some("[[Plan/Goals]]")
        );
        assert_eq!(
            wiki_link(&to, "Q3 [draft] | goals", Within::Cell).as_deref(),
            Some("[[Plan/Goals\\|Q3 draft goals]]")
        );
        assert_eq!(
            wiki_link(&path(&["Wiki", "a#b.md"]), "a#b", Within::Paragraph),
            None
        );
    }
}

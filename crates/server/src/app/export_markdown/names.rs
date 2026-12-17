//! The names of the files and folders of a Markdown export, and the text a file of it
//! begins with: a name any system the archive is opened on takes
//! ([`CleanFilename::windows_safe`] of the name a title makes), nothing a link would read
//! otherwise, none empty, one of its own in its folder; and the front matter a YAML
//! reader takes back the same.

use std::collections::HashSet;
use std::fmt::Write as _;

use fvoci_model::{CleanFilename, MAX_FILENAME_BYTES, is_invisible_or_control};
use unicode_segmentation::UnicodeSegmentation as _;

/// How many characters a name keeps of a title, its number or extension aside.
const NAME_CHARS: usize = 80;

/// How many bytes of UTF-8 a name keeps of a title: what is left of
/// [`MAX_FILENAME_BYTES`] for its number (` (2)`) and the extension of a file.
const NAME_BYTES: usize = MAX_FILENAME_BYTES - 32;

/// What a link to a name would read as more than a name: `#` its fragment, `%` an escape.
const NOT_IN_LINKS: [char; 2] = ['#', '%'];

/// `title` as a name, `fallback` where nothing of it is left: the name of a file the title
/// makes ([`CleanFilename::from_title`]), with `_` for what a link reads as more than a
/// name ([`NOT_IN_LINKS`]), without the blanks and dots at its ends, cut between graphemes
/// to [`NAME_CHARS`] and [`NAME_BYTES`], as Windows takes it. It is in NFC, so that
/// [`Folder`] tells names apart as the archive's entries will be.
pub(in crate::app) fn name_of(title: &str, fallback: &str) -> String {
    let Some(name) = CleanFilename::from_title(title) else {
        return fallback.to_owned();
    };
    let linked: String = name
        .as_str()
        .chars()
        .map(|character| {
            if NOT_IN_LINKS.contains(&character) {
                '_'
            } else {
                character
            }
        })
        .collect();
    let mut kept = String::new();
    let mut chars = 0;
    for grapheme in linked.trim_matches(is_blank_or_dot).graphemes(true) {
        chars += grapheme.chars().count();
        if chars > NAME_CHARS || kept.len() + grapheme.len() > NAME_BYTES {
            break;
        }
        kept.push_str(grapheme);
    }
    match CleanFilename::parse(kept.trim_end_matches(is_blank_or_dot)) {
        Ok(kept) => kept.windows_safe().into_string(),
        Err(_) => fallback.to_owned(),
    }
}

/// The stem and the extension of the name of a file of the export, from the name it was
/// uploaded with: its extension where it is a plain one (`.pdf`: a dot and 1 to 16 ASCII
/// letters or digits), else none; the stem is what [`name_of`] makes of the rest, `file`
/// where nothing is left.
pub(in crate::app) fn file_name_of(uploaded: &str) -> (String, &str) {
    let split = uploaded.rsplit_once('.').filter(|(stem, extension)| {
        !stem.is_empty()
            && (1..=16).contains(&extension.len())
            && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
    });
    match split {
        Some((stem, _)) => (name_of(stem, "file"), &uploaded[stem.len()..]),
        None => (name_of(uploaded, "file"), ""),
    }
}

/// What Windows drops at the end of a name, and what hides a file at its start: a blank or
/// a dot.
fn is_blank_or_dot(character: char) -> bool {
    character.is_whitespace() || character == '.'
}

/// The names given in one folder: each one of its own, whatever the case of its
/// letters (as a system that does not tell them apart reads them).
#[derive(Debug, Default)]
pub(in crate::app) struct Folder {
    taken: HashSet<String>,
}

impl Folder {
    /// A folder in which the names `reserved` are another's already: `files` at the top
    /// of an export, for its files.
    pub(in crate::app) fn reserving(reserved: &[&str]) -> Self {
        Self {
            taken: reserved.iter().map(|name| name.to_lowercase()).collect(),
        }
    }

    /// `stem` with `extension` (`.md`, or empty for a folder), made its own in the
    /// folder: ` (2)`, ` (3)` after the stem of one taken.
    pub(in crate::app) fn take(&mut self, stem: &str, extension: &str) -> String {
        let stem = self.take_stem(stem, &[extension]);
        format!("{stem}{extension}")
    }

    /// A stem of `stem` that is the folder's own with each of `extensions`, all at
    /// once: a page's file (`.md`) and the folder beside it of what is below it (no
    /// extension), neither of which may be another's (a page `Plan.md` beside a page
    /// `Plan` would have a folder `Plan.md` beside a file of that name).
    pub(in crate::app) fn take_stem(&mut self, stem: &str, extensions: &[&str]) -> String {
        let mut count = 1;
        loop {
            let candidate = if count == 1 {
                stem.to_owned()
            } else {
                format!("{stem} ({count})")
            };
            let names: Vec<String> = extensions
                .iter()
                .map(|extension| format!("{candidate}{extension}").to_lowercase())
                .collect();
            if names.iter().all(|name| !self.taken.contains(name)) {
                self.taken.extend(names);
                return candidate;
            }
            count += 1;
        }
    }
}

/// A value of the front matter, in double quotes: what YAML reads back as it was.
pub(in crate::app) fn yaml_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if is_invisible_or_control(character) => {
                let code = u32::from(character);
                if code > 0xFFFF {
                    let _ = write!(out, "\\U{code:08X}");
                } else {
                    let _ = write!(out, "\\u{code:04X}");
                }
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// The front matter of a file: `---`, a line each of `fields` whose value is not
/// empty and of `lists` that are not, and `---`.
pub(super) fn front_matter(fields: &[(&str, String)], lists: &[(&str, Vec<String>)]) -> String {
    let mut out = String::from("---\n");
    for (key, value) in fields {
        if !value.is_empty() {
            let _ = writeln!(out, "{key}: {}", yaml_text(value));
        }
    }
    for (key, values) in lists {
        if !values.is_empty() {
            let values: Vec<String> = values.iter().map(|value| yaml_text(value)).collect();
            let _ = writeln!(out, "{key}: [{}]", values.join(", "));
        }
    }
    out.push_str("---\n\n");
    out
}

#[cfg(test)]
mod tests {
    use unicode_normalization::UnicodeNormalization as _;

    use super::*;

    #[test]
    fn a_name_is_one_any_system_takes() {
        assert_eq!(
            name_of("Plan / Q3: draft?", "untitled"),
            "Plan _ Q3_ draft_"
        );
        assert_eq!(name_of("../../etc/passwd", "untitled"), "_.._etc_passwd");
        assert_eq!(name_of("..", "untitled"), "untitled");
        assert_eq!(name_of("  \u{202E}gpj.exe  ", "untitled"), "gpj.exe");
        assert_eq!(name_of("tab\tand\u{0}null", "untitled"), "tab_and_null");
        assert_eq!(name_of("CON", "untitled"), "_CON");
        assert_eq!(name_of("con.notes", "untitled"), "_con.notes");
        assert_eq!(name_of("Nul .tar", "untitled"), "_Nul .tar");
        assert_eq!(name_of("Console.notes", "untitled"), "Console.notes");
        assert_eq!(name_of("one\u{2028}two\u{2029}", "untitled"), "one two");
        assert_eq!(name_of("", "untitled"), "untitled");
        assert_eq!(name_of(&"a".repeat(200), "x").chars().count(), NAME_CHARS);
        let long = name_of(&"가".repeat(200), "x");
        assert_eq!(
            long,
            "가".repeat(NAME_BYTES / 3),
            "cut to the bytes left for its number"
        );
        assert_eq!(
            name_of(&"🇰🇷".repeat(60), "x"),
            "🇰🇷".repeat(NAME_BYTES / 8),
            "whole flags"
        );
        for title in ["NUL", "a:b", "x?", "#1", "COM¹.txt", "   ...   "] {
            let name = name_of(title, "untitled");
            let clean = CleanFilename::parse(&name).expect("a name");
            assert!(clean.is_windows_safe(), "{title:?}: {name:?}");
        }
        let nfd = "\u{1112}\u{116C}\u{110B}\u{1174}\u{1105}\u{1169}\u{11A8}";
        assert_eq!(
            name_of(nfd, "untitled"),
            "회의록",
            "NFD title normalizes to NFC"
        );
        let nfd_50 = "\u{1100}\u{1161}\u{11A8}".repeat(50);
        assert_eq!(
            name_of(&nfd_50, "untitled"),
            "각".repeat(50),
            "NFC normalization runs before NAME_CHARS truncation"
        );
        assert_eq!(
            name_of("\u{1100}\u{200B}\u{1161}", "untitled"),
            "가",
            "letters an invisible character parted compose once it goes"
        );
        assert_eq!(
            name_of("e\u{200D}\u{0301}", "untitled"),
            "\u{00E9}",
            "a mark a joiner parted composes with its letter"
        );
    }

    #[test]
    fn a_file_keeps_its_plain_extension() {
        for (uploaded, stem, extension) in [
            ("보고서.pdf", "보고서", ".pdf"),
            ("NUL.pdf", "_NUL", ".pdf"),
            ("a.b.HWP", "a.b", ".HWP"),
            ("archive.tar-gz", "archive.tar-gz", ""),
            ("Q#3.xlsx", "Q_3", ".xlsx"),
            (".pdf", "pdf", ""),
            ("?.pdf", "_", ".pdf"),
        ] {
            assert_eq!(
                file_name_of(uploaded),
                (stem.to_owned(), extension),
                "{uploaded:?}"
            );
        }
    }

    #[test]
    fn names_that_compose_alike_are_told_apart_in_a_folder() {
        let mut folder = Folder::default();
        let composed = folder.take(&name_of("가", "page"), ".md");
        let parted = folder.take(&name_of("\u{1100}\u{200B}\u{1161}", "page"), ".md");
        assert_eq!(composed, "가.md");
        assert_eq!(
            parted, "가 (2).md",
            "the second is its own, as the archive writes it"
        );
        let nfc_entry: String = parted.nfc().collect();
        assert_eq!(
            nfc_entry, parted,
            "already NFC: the archive's entry is this name"
        );
    }

    #[test]
    fn two_of_one_name_in_a_folder_are_told_apart() {
        let mut folder = Folder::default();
        assert_eq!(folder.take("Plan", ".md"), "Plan.md");
        assert_eq!(folder.take("plan", ".md"), "plan (2).md");
        assert_eq!(folder.take("Plan", ".md"), "Plan (3).md");
        assert_eq!(folder.take("Plan", ""), "Plan");
        // A page's file and its folder are taken together, and neither is another's.
        let mut folder = Folder::reserving(&["files"]);
        assert_eq!(folder.take_stem("Plan", &[".md", ""]), "Plan");
        assert_eq!(folder.take_stem("Plan.md", &[".md", ""]), "Plan.md (2)");
        assert_eq!(folder.take_stem("Files", &[""]), "Files (2)");
        assert_eq!(folder.take("files", ".md"), "files.md");
    }

    #[test]
    fn the_front_matter_reads_back_as_it_was() {
        let fields = [
            ("title", "say \"hi\"\n\\".to_owned()),
            ("icon", String::new()),
        ];
        let lists = [
            ("attachments", vec!["../files/a.pdf".to_owned()]),
            ("none", vec![]),
        ];
        assert_eq!(
            front_matter(&fields, &lists),
            "---\ntitle: \"say \\\"hi\\\"\\n\\\\\"\nattachments: [\"../files/a.pdf\"]\n---\n\n"
        );
        assert_eq!(yaml_text("a\u{202E}b"), "\"a\\u202Eb\"");
        assert_eq!(yaml_text("a\u{2028}b"), "\"a\\u2028b\"");
        assert_eq!(yaml_text("\u{E0001}"), "\"\\U000E0001\"");
        assert_eq!(name_of("Q#3 at 100%", "x"), "Q_3 at 100_");
    }
}

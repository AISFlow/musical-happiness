//! The links by title of a vault's notes (`[[name]]`, `[[folder/name|shown]]`) and its
//! embeds (`![[picture.png]]`), written as the Markdown the import reads
//! ([`rewrite`]): one to a note or a file of the vault as a relative link to it, which
//! becomes a reference or the file; one to nothing of it as the text it is, which stays
//! a link by title that waits for its page. What is code is left as it is.

use std::collections::HashMap;

use fvoci_model::knowledge::name_key;

/// Where the notes and files of a vault are, by what a link by title names them by.
#[derive(Debug, Default)]
pub(in crate::app) struct VaultIndex {
    /// The notes by their folded path from the vault's top, without `.md`.
    notes_by_path: HashMap<String, String>,
    /// The notes by their folded name, the first of a name in the order of their paths.
    notes_by_name: HashMap<String, String>,
    /// The notes by their folded title and other names.
    notes_by_title: HashMap<String, String>,
    /// The other files by their folded path.
    files_by_path: HashMap<String, String>,
    /// The other files by their folded name.
    files_by_name: HashMap<String, String>,
}

impl VaultIndex {
    /// Counts the note at `path` (from the vault's top, `.md` with it).
    pub(in crate::app) fn note(&mut self, path: &str) {
        let stem = path.rsplit_once('.').map_or(path, |(stem, _)| stem);
        self.notes_by_path
            .entry(name_key(stem))
            .or_insert_with(|| path.to_owned());
        let name = stem.rsplit('/').next().unwrap_or(stem);
        self.notes_by_name
            .entry(name_key(name))
            .or_insert_with(|| path.to_owned());
    }

    /// Counts a title or another name of the note at `path`.
    pub(in crate::app) fn named(&mut self, name: &str, path: &str) {
        if !name.trim().is_empty() {
            self.notes_by_title
                .entry(name_key(name.trim()))
                .or_insert_with(|| path.to_owned());
        }
    }

    /// Counts the file at `path`, which is no note.
    pub(super) fn file(&mut self, path: &str) {
        self.files_by_path
            .entry(name_key(path))
            .or_insert_with(|| path.to_owned());
        let name = path.rsplit('/').next().unwrap_or(path);
        self.files_by_name
            .entry(name_key(name))
            .or_insert_with(|| path.to_owned());
    }

    /// The note a link by title names: by its path, its name, its title or another name.
    pub(in crate::app) fn note_of(&self, target: &str) -> Option<&str> {
        let key = name_key(target.trim().trim_start_matches('/'));
        let key = key.strip_suffix(".md").unwrap_or(&key);
        self.notes_by_path
            .get(key)
            .or_else(|| self.notes_by_name.get(key))
            .or_else(|| self.notes_by_title.get(key))
            .map(String::as_str)
    }

    /// The file an embed names: by its path or its name.
    fn file_of(&self, target: &str) -> Option<&str> {
        let key = name_key(target.trim().trim_start_matches('/'));
        self.files_by_path
            .get(&key)
            .or_else(|| self.files_by_name.get(&key))
            .map(String::as_str)
    }
}

/// The note's Markdown, of the folder `base_dir`, with its links by title and embeds
/// written as Markdown the import reads.
pub(super) fn rewrite(markdown: &str, base_dir: &str, index: &VaultIndex) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut fence: Option<String> = None;
    for line in markdown.split_inclusive('\n') {
        let opened = line.trim_start_matches(' ');
        let marker: String = opened
            .chars()
            .take_while(|c| matches!(c, '`' | '~'))
            .collect();
        if let Some(open) = &fence {
            if marker.len() >= open.len() && marker.starts_with(&open[..1]) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if marker.len() >= 3 && line.len() - opened.len() <= 3 {
            fence = Some(marker);
            out.push_str(line);
            continue;
        }
        let row = if opened.starts_with('|') {
            Row::Table
        } else {
            Row::Prose
        };
        let at = Within {
            base_dir,
            index,
            row,
        };
        rewrite_line(line, at, &mut out);
    }
    out
}

/// Whether a line is a row of a table, where a `|` of a link is written `\|`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Prose,
    Table,
}

/// A link by title, or an embed (`![[…]]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Linked {
    Link,
    Embed,
}

/// Where the text of a line is: the note's folder, the vault, and the line.
#[derive(Clone, Copy)]
struct Within<'a> {
    base_dir: &'a str,
    index: &'a VaultIndex,
    row: Row,
}

/// Whether the byte at `index` is preceded by an odd number of backslashes.
fn escaped_at(text: &str, index: usize) -> bool {
    text[..index]
        .bytes()
        .rev()
        .take_while(|byte| *byte == b'\\')
        .count()
        % 2
        == 1
}

/// One line outside code blocks: each span of code is left as it is.
fn rewrite_line(line: &str, at: Within<'_>, out: &mut String) {
    if !line.contains('`') {
        rewrite_text(line, at, out);
        return;
    }
    // Index every raw run of backticks once so unmatched decreasing runs stay O(N log N).
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut by_len: HashMap<usize, Vec<usize>> = HashMap::new();
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let start = index;
            while index < bytes.len() && bytes[index] == b'`' {
                index += 1;
            }
            let len = index - start;
            runs.push((start, len));
            by_len.entry(len).or_default().push(start);
        } else {
            index += 1;
        }
    }
    let mut cursor = 0;
    for (start, len) in runs {
        if start < cursor {
            continue;
        }
        // A backslash escapes only the single opening backtick right after it.
        let (open_start, open_len) = if escaped_at(line, start) {
            if len == 1 {
                continue;
            }
            (start + 1, len - 1)
        } else {
            (start, len)
        };
        let min_close = open_start + open_len;
        let close = by_len.get(&open_len).and_then(|positions| {
            let pos = positions.partition_point(|&p| p < min_close);
            positions.get(pos).copied()
        });
        if let Some(close_start) = close {
            rewrite_text(&line[cursor..open_start], at, out);
            let span_end = close_start + open_len;
            out.push_str(&line[open_start..span_end]);
            cursor = span_end;
        }
    }
    rewrite_text(&line[cursor..], at, out);
}

/// Text with links by title in it.
fn rewrite_text(text: &str, at: Within<'_>, out: &mut String) {
    let mut rest = text;
    while let Some(open) = rest.find("[[") {
        let inside = &rest[open + 2..];
        let Some(close) = inside
            .find(['[', ']'])
            .filter(|at| inside[*at..].starts_with("]]"))
        else {
            out.push_str(&rest[..open + 2]);
            rest = inside;
            continue;
        };
        let linked = if rest[..open].ends_with('!') && !rest[..open].ends_with("\\!") {
            Linked::Embed
        } else {
            Linked::Link
        };
        let before = match linked {
            Linked::Embed => &rest[..open - 1],
            Linked::Link => &rest[..open],
        };
        out.push_str(before);
        out.push_str(&link_of(&inside[..close], linked, at));
        rest = &inside[close + 2..];
    }
    out.push_str(rest);
}

/// What a link by title or an embed becomes.
fn link_of(inner: &str, linked: Linked, at: Within<'_>) -> String {
    let Within {
        base_dir,
        index,
        row,
    } = at;
    let embed = linked == Linked::Embed;
    let unbarred = inner.replace("\\|", "|");
    let (target, shown) = unbarred.split_once('|').unwrap_or((&unbarred, ""));
    let path = target.split(['#', '^']).next().unwrap_or_default();
    let shown = if shown.trim().is_empty() { path } else { shown };
    let shown = shown.replace(['[', ']', '\n'], " ");
    let shown = shown.trim();
    let shown = if row == Row::Table {
        shown.replace('|', "\\|")
    } else {
        shown.to_owned()
    };
    if embed && let Some(file) = index.file_of(path) {
        return format!("![{shown}]({})", destination(base_dir, file));
    }
    if let Some(note) = index.note_of(path) {
        return format!("[{shown}]({})", destination(base_dir, note));
    }
    if !embed && let Some(file) = index.file_of(path) {
        return format!("[{shown}]({})", destination(base_dir, file));
    }
    // Nothing of the vault: the text it is, each mark of it escaped, a `|` of a table's
    // as a table has it.
    let mut text = String::from(if embed { "!\\[\\[" } else { "\\[\\[" });
    let mut letters = inner.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\\' && letters.peek() == Some(&'|') && row == Row::Table {
            letters.next();
            text.push_str("\\|");
        } else if letter.is_ascii_punctuation() {
            text.push('\\');
            text.push(letter);
        } else {
            text.push(letter);
        }
    }
    text.push_str("\\]\\]");
    text
}

/// The relative link from a note of the folder `base_dir` to `to`, in `<…>`, its `%`,
/// `#`, `?`, `<` and `>` written as a link reads them.
fn destination(base_dir: &str, to: &str) -> String {
    let from: Vec<&str> = base_dir
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let parts: Vec<&str> = to.split('/').collect();
    let folders = &parts[..parts.len().saturating_sub(1)];
    let common = from
        .iter()
        .zip(folders)
        .take_while(|(one, other)| one == other)
        .count();
    let mut path = "../".repeat(from.len() - common);
    path.push_str(&parts[common..].join("/"));
    let mut written = String::with_capacity(path.len() + 2);
    written.push('<');
    for letter in path.chars() {
        match letter {
            '%' => written.push_str("%25"),
            '#' => written.push_str("%23"),
            '?' => written.push_str("%3F"),
            '<' => written.push_str("%3C"),
            '>' => written.push_str("%3E"),
            letter => written.push(letter),
        }
    }
    written.push('>');
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> VaultIndex {
        let mut index = VaultIndex::default();
        index.note("Plan.md");
        index.note("Work/Q3 Goals.md");
        index.named("Roadmap", "Plan.md");
        index.file("attachments/chart 1.png");
        index
    }

    #[test]
    fn links_to_the_vault_become_relative_links() {
        let index = index();
        assert_eq!(
            rewrite(
                "See [[q3 goals|the goals]] and [[Roadmap#Now]].\n",
                "Work",
                &index
            ),
            "See [the goals](<Q3 Goals.md>) and [Roadmap](<../Plan.md>).\n"
        );
        assert_eq!(
            rewrite("![[chart 1.png]] ![[Work/Q3 Goals]]", "", &index),
            "![chart 1.png](<attachments/chart 1.png>) [Work/Q3 Goals](<Work/Q3 Goals.md>)"
        );
    }

    #[test]
    fn links_to_nothing_stay_text_and_code_is_left() {
        let index = index();
        assert_eq!(
            rewrite(
                "[[New_note|shown]] `[[Plan]]`\n```\n[[Plan]]\n```\n| [[Gone\\|x]] |\n",
                "",
                &index
            ),
            "\\[\\[New\\_note\\|shown\\]\\] `[[Plan]]`\n```\n[[Plan]]\n```\n| \\[\\[Gone\\|x\\]\\] |\n"
        );
        assert_eq!(destination("a/b", "a/100%#.md"), "<../100%25%23.md>");
    }

    #[test]
    fn escaped_backticks_and_table_pipes_stay_valid() {
        let index = index();
        assert_eq!(
            rewrite("\\`foo [[Plan]] \\` and \\\\`[[Plan]]`\n", "", &index),
            "\\`foo [Plan](<Plan.md>) \\` and \\\\`[[Plan]]`\n"
        );
        assert_eq!(
            rewrite("| [[Plan\\|A \\| B]] |\n", "", &index),
            "| [A \\| B](<Plan.md>) |\n"
        );
    }
}

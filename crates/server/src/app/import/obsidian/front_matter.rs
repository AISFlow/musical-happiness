//! The front matter of a note of a vault: the YAML between two lines of `---` at its
//! top, as such a vault writes it, read as far as a page keeps it ([`read`]): keys of
//! scalars, quoted or plain, of lists (`[a, b]` or a line `- a` each) and of a block of
//! text (`|`, `>`). A map, an anchor, a tag and what else YAML has is not read, and its
//! key is told of as unread ([`Yaml::Unread`]).

//! What is not read, or past the size or key bound, is told of.

use std::collections::HashSet;

/// The most bytes of YAML front matter read from one note.
pub(in crate::app) const FRONT_MATTER_MAX_BYTES: usize = 64 * 1024;

/// The most distinct keys read from one note's front matter.
pub(super) const FRONT_MATTER_MAX_KEYS: usize = 1000;

/// What [`read`] took from a note's front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) struct ReadFrontMatter {
    /// The keys and values in their order, each key once (the first).
    pub(in crate::app) entries: Vec<(String, Yaml)>,
    /// Whether the front matter went past [`FRONT_MATTER_MAX_BYTES`] or [`FRONT_MATTER_MAX_KEYS`].
    pub(in crate::app) truncated: bool,
}

/// A value of front matter as it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app) enum Yaml {
    /// A scalar written plain, read as what it says: a number, a day, a text.
    Plain(String),
    /// A scalar quoted, or a block of text: a text whatever it says.
    Quoted(String),
    /// A list of scalars.
    List(Vec<String>),
    /// Nothing after the key, or `null`.
    Empty,
    /// What is not read.
    Unread,
}

/// The front matter at the top of `text` and the rest of it; none and `text` where it
/// does not start with a line of `---` that another closes (`---` or `...`).
pub(in crate::app) fn split(text: &str) -> (Option<&str>, &str) {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let Some(after) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text);
    };
    let mut at = 0;
    for line in after.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare == "---" || bare == "..." {
            return (Some(&after[..at]), &after[at + line.len()..]);
        }
        at += line.len();
    }
    (None, text)
}

/// Slices `yaml` to at most [`FRONT_MATTER_MAX_BYTES`] at a line break.
fn bounded_yaml(yaml: &str) -> (&str, bool) {
    if yaml.len() <= FRONT_MATTER_MAX_BYTES {
        return (yaml, false);
    }
    // `b'\n'` is ASCII and never sits inside a multi-byte UTF-8 sequence.
    let end = yaml.as_bytes()[..FRONT_MATTER_MAX_BYTES]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |pos| pos + 1);
    (&yaml[..end], true)
}

/// The keys of front matter and their values, in their order, each key once (the first),
/// bounded by [`FRONT_MATTER_MAX_BYTES`] and [`FRONT_MATTER_MAX_KEYS`].
pub(in crate::app) fn read(yaml: &str) -> ReadFrontMatter {
    let (yaml, mut truncated) = bounded_yaml(yaml);
    let lines: Vec<&str> = yaml.lines().collect();
    let mut entries: Vec<(String, Yaml)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        at += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') || indented(line) {
            continue;
        }
        let Some((key, rest)) = key_of(line) else {
            continue;
        };
        let below = lines[at..]
            .iter()
            .take_while(|line| line.trim().is_empty() || indented(line))
            .count();
        let value = value_of(rest.trim(), &lines[at..at + below]);
        at += below;
        if seen.contains(&key) {
            continue;
        }
        if entries.len() >= FRONT_MATTER_MAX_KEYS {
            truncated = true;
            break;
        }
        seen.insert(key.clone());
        entries.push((key, value));
    }
    ReadFrontMatter { entries, truncated }
}

fn indented(line: &str) -> bool {
    line.starts_with([' ', '\t'])
}

/// The key of a line of a map and what follows its `:`.
fn key_of(line: &str) -> Option<(String, &str)> {
    if let Some(quote @ ('"' | '\'')) = line.chars().next() {
        let (key, used) = quoted(line, quote)?;
        let rest = line[used..].trim_start().strip_prefix(':')?;
        return Some((key, rest));
    }
    let colon = line
        .match_indices(':')
        .find(|(at, _)| line[at + 1..].is_empty() || line[at + 1..].starts_with([' ', '\t']))?
        .0;
    let key = line[..colon].trim();
    (!key.is_empty()).then(|| (key.to_owned(), &line[colon + 1..]))
}

/// The value after a key, with the lines indented below it.
fn value_of(rest: &str, below: &[&str]) -> Yaml {
    let items: Vec<&str> = below
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    if rest.is_empty() || rest.starts_with('#') {
        if items.is_empty() {
            return Yaml::Empty;
        }
        if items
            .iter()
            .all(|item| *item == "-" || item.starts_with("- "))
        {
            return Yaml::List(
                items
                    .iter()
                    .filter_map(|item| match scalar(item.trim_start_matches('-').trim()) {
                        Yaml::Plain(text) | Yaml::Quoted(text) => Some(text),
                        _ => None,
                    })
                    .collect(),
            );
        }
        return Yaml::Unread;
    }
    if let Some(style) = rest.strip_prefix(['|', '>']) {
        let kept = rest.starts_with('|');
        if !style.trim().trim_start_matches(['-', '+']).is_empty() {
            return Yaml::Unread;
        }
        let text = items.join(if kept { "\n" } else { " " });
        return Yaml::Quoted(text);
    }
    if !items.is_empty() {
        return Yaml::Unread;
    }
    if let Some(inside) = rest.strip_prefix('[') {
        return flow_list(inside);
    }
    scalar(rest)
}

/// `a, "b", c]`: the scalars of a list on one line, up to its `]`.
fn flow_list(inside: &str) -> Yaml {
    let mut items = Vec::new();
    let mut rest = inside.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix(']') {
            return if after.trim().is_empty() || after.trim().starts_with('#') {
                Yaml::List(items)
            } else {
                Yaml::Unread
            };
        }
        let (item, used) = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => match quoted(rest, quote) {
                Some(found) => found,
                None => return Yaml::Unread,
            },
            Some(_) => {
                let end = rest.find([',', ']']).unwrap_or(rest.len());
                (rest[..end].trim().to_owned(), end)
            }
            None => return Yaml::Unread,
        };
        if item.starts_with(['[', '{']) {
            return Yaml::Unread;
        }
        if !item.is_empty() {
            items.push(item);
        }
        rest = rest[used..].trim_start();
        rest = rest.strip_prefix(',').map_or(rest, str::trim_start);
        if rest.is_empty() {
            return Yaml::Unread;
        }
    }
}

/// A scalar as it is written: quoted, or plain up to a comment.
fn scalar(written: &str) -> Yaml {
    match written.chars().next() {
        Some(quote @ ('"' | '\'')) => match quoted(written, quote) {
            Some((text, used))
                if written[used..].trim().is_empty() || written[used..].trim().starts_with('#') =>
            {
                Yaml::Quoted(text)
            }
            _ => Yaml::Unread,
        },
        Some('{' | '[' | '&' | '*' | '!' | '%' | '@' | '`') => Yaml::Unread,
        Some(_) => {
            let text = written.split(" #").next().unwrap_or_default().trim();
            match text {
                "" | "~" | "null" | "Null" | "NULL" => Yaml::Empty,
                text => Yaml::Plain(text.to_owned()),
            }
        }
        None => Yaml::Empty,
    }
}

/// The text of a quoted scalar at the start of `written` and how many bytes it took.
fn quoted(written: &str, quote: char) -> Option<(String, usize)> {
    let mut text = String::new();
    let mut letters = written.char_indices().skip(1).peekable();
    while let Some((at, letter)) = letters.next() {
        match letter {
            '\'' if quote == '\'' => {
                if letters.peek().is_some_and(|(_, next)| *next == '\'') {
                    letters.next();
                    text.push('\'');
                } else {
                    return Some((text, at + 1));
                }
            }
            '"' if quote == '"' => return Some((text, at + 1)),
            '\\' if quote == '"' => {
                let (_, escaped) = letters.next()?;
                match escaped {
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    'r' => text.push('\r'),
                    '0' => text.push('\0'),
                    'u' | 'U' | 'x' => {
                        let digits = match escaped {
                            'u' => 4,
                            'U' => 8,
                            _ => 2,
                        };
                        let mut code = String::new();
                        for _ in 0..digits {
                            code.push(letters.next()?.1);
                        }
                        text.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                    }
                    other => text.push(other),
                }
            }
            letter => text.push(letter),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain_text(text: &str) -> Yaml {
        Yaml::Plain(text.to_owned())
    }

    fn quoted_text(text: &str) -> Yaml {
        Yaml::Quoted(text.to_owned())
    }

    #[test]
    fn the_front_matter_is_split_from_the_note() {
        assert_eq!(split("---\na: 1\n---\nBody\n"), (Some("a: 1\n"), "Body\n"));
        assert_eq!(split("\u{FEFF}---\r\n...\r\nx"), (Some(""), "x"));
        assert_eq!(split("--- \na: 1\n---\n"), (None, "--- \na: 1\n---\n"));
        assert_eq!(split("---\na: 1\n"), (None, "---\na: 1\n"));
    }

    #[test]
    fn scalars_lists_and_blocks_are_read() {
        let read = read(concat!(
            "title: \"Plan \\\"B\\\" \\u00e9\"\n",
            "aliases:\n  - Roadmap\n  - 'It''s'\n",
            "tags: [a, \"b/c\", d]\n",
            "done: false\n",
            "due: 2026-12-08 # the day\n",
            "\"my key!\": x\n",
            "nested:\n  inner: 1\n",
            "empty:\n",
            "notes: |\n  one\n  two\n",
            "url: https://example.com/a#b\n",
            "title: second\n",
        ));
        assert_eq!(
            read.entries,
            [
                ("title".to_owned(), quoted_text("Plan \"B\" é")),
                (
                    "aliases".to_owned(),
                    Yaml::List(vec!["Roadmap".into(), "It's".into()])
                ),
                (
                    "tags".to_owned(),
                    Yaml::List(vec!["a".into(), "b/c".into(), "d".into()])
                ),
                ("done".to_owned(), plain_text("false")),
                ("due".to_owned(), plain_text("2026-12-08")),
                ("my key!".to_owned(), plain_text("x")),
                ("nested".to_owned(), Yaml::Unread),
                ("empty".to_owned(), Yaml::Empty),
                ("notes".to_owned(), quoted_text("one\ntwo")),
                ("url".to_owned(), plain_text("https://example.com/a#b")),
            ]
        );
        assert!(!read.truncated);
    }

    #[test]
    fn what_is_not_read_says_so() {
        let parsed = read("a: {b: 1}\nc: [d, [e]]\nf: [g\n");
        assert_eq!(
            parsed.entries,
            [
                ("a".to_owned(), Yaml::Unread),
                ("c".to_owned(), Yaml::Unread),
                ("f".to_owned(), Yaml::Unread),
            ]
        );
        assert!(!parsed.truncated);
    }

    #[test]
    fn hostile_large_front_matter_is_bounded_and_fast() {
        use std::fmt::Write as _;
        let mut yaml = String::with_capacity(2_400_000);
        for index in 0..200_000 {
            let _ = writeln!(yaml, "k{index:06}: 1");
        }
        let started = std::time::Instant::now();
        let parsed = read(&yaml);
        assert!(parsed.truncated);
        assert_eq!(parsed.entries.len(), FRONT_MATTER_MAX_KEYS);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "took {:?}",
            started.elapsed()
        );
    }
}

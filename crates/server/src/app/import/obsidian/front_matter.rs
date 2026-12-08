//! The front matter of a note of a vault: the YAML between two lines of `---` at its
//! top, as such a vault writes it, read as far as a page keeps it ([`read`]): keys of
//! scalars, quoted or plain, of lists (`[a, b]` or a line `- a` each) and of a block of
//! text (`|`, `>`). A map, an anchor, a tag and what else YAML has is not read, and its
//! key is told of as unread ([`Yaml::Unread`]).

/// A value of front matter as it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Yaml {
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
pub(super) fn split(text: &str) -> (Option<&str>, &str) {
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

/// The keys of front matter and their values, in their order, each key once (the first).
pub(super) fn read(yaml: &str) -> Vec<(String, Yaml)> {
    let lines: Vec<&str> = yaml.lines().collect();
    let mut read: Vec<(String, Yaml)> = Vec::new();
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
        if !read.iter().any(|(known, _)| *known == key) {
            read.push((key, value));
        }
    }
    read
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
            read,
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
    }

    #[test]
    fn what_is_not_read_says_so() {
        assert_eq!(
            read("a: {b: 1}\nc: [d, [e]]\nf: [g\n"),
            [
                ("a".to_owned(), Yaml::Unread),
                ("c".to_owned(), Yaml::Unread),
                ("f".to_owned(), Yaml::Unread),
            ]
        );
    }
}

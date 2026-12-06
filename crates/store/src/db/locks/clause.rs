//! Whether the text of a statement holds a locking clause, however it was put together.

/// The words after `FOR` that make a locking clause, in lowercase.
const LOCKS: [&[&str]; 4] = [
    &["update"],
    &["no", "key", "update"],
    &["share"],
    &["key", "share"],
];

/// Whether `text` holds a locking clause: `FOR` and then `UPDATE`, `NO KEY UPDATE`,
/// `SHARE` or `KEY SHARE`, as words in any case with anything but a word between.
pub(super) fn holds_locking_clause(text: &str) -> bool {
    let words: Vec<String> = without_comments(text)
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.iter().enumerate().any(|(at, word)| {
        let after = &words[at + 1..];
        word == "for"
            && LOCKS.iter().any(|lock| {
                lock.len() <= after.len() && after.iter().zip(lock.iter()).all(|(a, b)| a == b)
            })
    })
}

/// `text` with its comments (`/* … */`, `-- …`) put out of it, each as a space.
fn without_comments(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['/', '-']) {
        let (before, from) = rest.split_at(at);
        kept.push_str(before);
        let (end, after) = if let Some(inside) = from.strip_prefix("/*") {
            ("*/", inside)
        } else if let Some(inside) = from.strip_prefix("--") {
            ("\n", inside)
        } else {
            kept.push_str(&from[..1]);
            rest = &from[1..];
            continue;
        };
        kept.push(' ');
        rest = after.split_once(end).map_or("", |(_, past)| past);
    }
    kept.push_str(rest);
    kept
}

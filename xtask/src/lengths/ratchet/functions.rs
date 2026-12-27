//! The functions of the step "lengths ratchet".
//!
//! Only a test may have more than [`GROWING_FUNCTION_LINES`] lines by the step
//! "lengths"; here one that has them had as many where the change is measured from. A
//! function is the one it was by its file (a file moved, once git is told of the move with
//! `git mv` or `git add`, is the file it was) and its name; of several with one name, the
//! longest now is held to the longest then. One whose place is gone is found again by its
//! own name in the same crate, so that a long file of tests can be split without rewriting
//! the tests in it. One given another name is new.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context as _, Result};

use super::super::measure::measure_source;
use super::{Before, GROWING_FUNCTION_LINES, text_at};
use crate::files::is_rust;
use crate::lengths::{Length, Subject};

/// Says each function in what the change touched that grew past what it may.
///
/// # Errors
///
/// Fails if a file, or what it was, cannot be read or does not parse.
pub(super) fn grown(root: &Path, before: &Before) -> Result<Vec<String>> {
    let mut now = Vec::new();
    let touched = before.paths.iter().map(|(path, _)| path);
    for file in touched.chain(before.untracked.iter().filter(|file| is_rust(file))) {
        match std::fs::read_to_string(root.join(file)) {
            Ok(source) => now.extend(functions(file, &source)?),
            // The change removed it.
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("reading {file}")),
        }
    }
    if now
        .iter()
        .all(|length| length.lines <= GROWING_FUNCTION_LINES)
    {
        return Ok(Vec::new());
    }
    let mut then = Vec::new();
    for (path, was) in before.paths.iter().filter(|(_, was)| is_rust(was)) {
        if let Some(source) = text_at(root, &before.commit, was)? {
            then.extend(functions(path, &source)?);
        }
    }
    Ok(judge(now, then, &before.commit))
}

/// The functions of a source, as those of `file`.
fn functions(file: &str, source: &str) -> Result<Vec<Length>> {
    let measured = measure_source(file, source).with_context(|| format!("reading {file}"))?;
    Ok(measured
        .lengths
        .into_iter()
        .filter(|length| matches!(length.subject, Subject::Function { .. }))
        .collect())
}

/// Says each function of `now` with more than [`GROWING_FUNCTION_LINES`] lines that is
/// longer than it was in `then`, or was not there.
fn judge(mut now: Vec<Length>, mut then: Vec<Length>, commit: &str) -> Vec<String> {
    now.sort_by_key(|length| std::cmp::Reverse(length.lines));
    then.sort_by_key(|length| length.lines);
    // The lengths under each name, the longest last.
    let mut in_place: HashMap<Subject, Vec<usize>> = HashMap::new();
    for Length { subject, lines, .. } in then {
        in_place.entry(subject).or_default().push(lines);
    }
    let (mut held, mut without_place) = (Vec::new(), Vec::new());
    for length in now {
        match in_place.get_mut(&length.subject).and_then(Vec::pop) {
            Some(had) => held.push((length, had)),
            None => without_place.push(length),
        }
    }
    let mut gone: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (subject, lines) in in_place {
        gone.entry(own_name(&subject)).or_default().extend(lines);
    }
    for lines in gone.values_mut() {
        lines.sort_unstable();
    }
    for length in without_place {
        let had = gone.get_mut(&own_name(&length.subject)).and_then(Vec::pop);
        held.push((length, had.unwrap_or(0)));
    }
    held.retain(|(length, had)| length.lines > GROWING_FUNCTION_LINES.max(*had));
    held.sort_by(|(one, _), (other, _)| (&one.subject, one.at).cmp(&(&other.subject, other.at)));
    held.into_iter()
        .map(|(Length { subject, lines, at }, had)| {
            format!(
                "{}:{at}: {subject} has {lines} lines, {had} at {commit}; a function of at \
                 most {GROWING_FUNCTION_LINES} lines may not grow past them, a longer one \
                 not at all",
                subject.file(),
            )
        })
        .collect()
}

/// The crate of a function, by its directory, and its name without what is around it.
fn own_name(subject: &Subject) -> (String, String) {
    let file = subject.file();
    let end = ["/src/", "/tests/"]
        .iter()
        .filter_map(|part| file.find(part))
        .min();
    let name = match subject {
        Subject::File(_) => "",
        Subject::Function { name, .. } => name.rsplit("::").next().unwrap_or(name),
    };
    (file[..end.unwrap_or(0)].to_owned(), name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Functions as `(file, name, lines)`.
    type Functions = &'static [(&'static str, &'static str, usize)];

    fn lengths(functions: Functions) -> Vec<Length> {
        let length = |&(file, name, lines): &(&str, &str, usize)| Length {
            subject: Subject::Function {
                file: file.to_owned(),
                name: name.to_owned(),
            },
            lines,
            at: 1,
        };
        functions.iter().map(length).collect()
    }

    #[test]
    fn a_long_function_shrinks_or_stays_and_none_becomes_long() {
        let cases: [(&str, Functions, Functions, &[usize]); 10] = [
            ("a new one at the limit", &[], &[("a", "t", 100)], &[]),
            ("a new one past it", &[], &[("a", "t", 101)], &[101]),
            (
                "one that crosses it",
                &[("a", "t", 100)],
                &[("a", "t", 101)],
                &[101],
            ),
            (
                "a long one as it was",
                &[("a", "t", 150)],
                &[("a", "t", 150)],
                &[],
            ),
            (
                "one more line",
                &[("a", "t", 150)],
                &[("a", "t", 151)],
                &[151],
            ),
            (
                "two of one name, the shorter grown",
                &[("a", "t", 150), ("a", "t", 120)],
                &[("a", "t", 121), ("a", "t", 150)],
                &[121],
            ),
            (
                "moved to a file of its own",
                &[("crates/a/src/b.rs", "tests::t", 150)],
                &[("crates/a/tests/b.rs", "t", 150)],
                &[],
            ),
            (
                "gone from one crate, new in another",
                &[("crates/a/src/b.rs", "t", 150)],
                &[("crates/c/src/b.rs", "t", 140)],
                &[140],
            ),
            (
                "moved and grown",
                &[("a", "tests::t", 150)],
                &[("b", "t", 151)],
                &[151],
            ),
            (
                "copied: the first is where it was",
                &[("a", "t", 150)],
                &[("a", "t", 90), ("b", "t", 150)],
                &[150],
            ),
        ];
        for (case, then, now, grown) in cases {
            let found = judge(lengths(now), lengths(then), "abc");
            assert_eq!(found.len(), grown.len(), "{case}: {found:?}");
            for (line, lines) in found.iter().zip(grown) {
                assert!(
                    line.contains(&format!("has {lines} lines")),
                    "{case}: {line}"
                );
            }
        }
    }
}

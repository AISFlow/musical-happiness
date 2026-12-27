//! The production code of the web app, read for the guards: the TypeScript and Svelte
//! files git tracks under `apps/web/src`, but those a generator writes: the files a
//! script of `apps/web/package.json` names after `-o` (`api:types` writes
//! `src/lib/api/contract.ts`). Tests, stories and tools live outside `src`.
//!
//! The code is lexed just enough to tell code from what is not: [`lex`] blanks the
//! insides of strings, templates, regular expressions and comments, so that a guard that
//! looks for braces or calls in [`Lexed::masked`] is not misled by text.

use std::ops::Range;
use std::path::Path;

use anyhow::{Context as _, Result};

use crate::names;

pub(crate) mod palette;
pub(crate) mod raw_state;
mod regex;

use self::regex::{Before, is_name, regex_end};

/// The directory of the web app's code, from the workspace root.
const SOURCES: &str = "apps/web/src/";

/// The web app, from the workspace root, and its manifest there.
const APP: &str = "apps/web/";
const MANIFEST: &str = "package.json";

/// The words that, after a script's generator, name the file it writes.
const OUTPUT_FLAGS: [&str; 2] = ["-o", "--output"];

/// A production file of the web app.
#[derive(Debug)]
pub(crate) struct WebSource {
    /// The file from the workspace root.
    pub(crate) file: String,
    pub(crate) text: String,
}

impl WebSource {
    /// The script of the file with the line it starts on: the whole of a TypeScript
    /// file, the `<script>` blocks of a Svelte file.
    pub(crate) fn scripts(&self) -> Vec<(usize, &str)> {
        if !self.file.ends_with(".svelte") {
            return vec![(1, self.text.as_str())];
        }
        self.bodies(Section::Script)
            .map(|body| (line_of(&self.text, body.start), &self.text[body]))
            .collect()
    }

    /// The bodies of a component's `<style>` blocks, as byte ranges; none of a script.
    pub(crate) fn styles(&self) -> Vec<Range<usize>> {
        if !self.file.ends_with(".svelte") {
            return Vec::new();
        }
        self.bodies(Section::Style).collect()
    }

    /// A component's markup: what is outside its `<script>` and `<style>` blocks, as byte
    /// ranges; none of a script.
    pub(crate) fn markup(&self) -> Vec<Range<usize>> {
        if !self.file.ends_with(".svelte") {
            return Vec::new();
        }
        let mut markup = Vec::new();
        let mut from = 0;
        for (section, range) in sections(&self.text) {
            if section != Section::Comment {
                markup.push(from..range.start);
                from = range.end;
            }
        }
        markup.push(from..self.text.len());
        markup
    }

    /// The comments of the file's markup, `<!-- … -->`, with their lines: outside its
    /// `<script>` and `<style>` blocks, where `<!--` is text of the code.
    pub(crate) fn markup_comments(&self) -> Vec<(usize, &str)> {
        if !self.file.ends_with(".svelte") {
            return Vec::new();
        }
        self.bodies(Section::Comment)
            .map(|body| (line_of(&self.text, body.start), &self.text[body]))
            .collect()
    }

    /// The bodies of the component's top-level sections of the kind `kind`.
    fn bodies(&self, kind: Section) -> impl Iterator<Item = Range<usize>> {
        sections(&self.text)
            .into_iter()
            .filter_map(move |(section, body)| (section == kind).then_some(body))
    }
}

/// A top-level section of a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Script,
    Style,
    Comment,
}

impl Section {
    /// How the section opens, and how it ends.
    const fn delimiters(self) -> (&'static str, &'static str) {
        match self {
            Self::Script => ("<script", "</script>"),
            Self::Style => ("<style", "</style>"),
            Self::Comment => ("<!--", "-->"),
        }
    }
}

/// The bodies of a component's `<script>` and `<style>` blocks and of its markup's
/// comments, as byte ranges, in order and apart: read in one pass, so that a `<style>`
/// in a script's text, or a `<script>` in a comment, is no section of its own. A section
/// left open runs to the end of the file.
fn sections(text: &str) -> Vec<(Section, Range<usize>)> {
    const KINDS: [Section; 3] = [Section::Script, Section::Style, Section::Comment];
    let mut found = Vec::new();
    let mut from = 0;
    loop {
        let next = KINDS
            .iter()
            .filter_map(|&kind| {
                text[from..]
                    .find(kind.delimiters().0)
                    .map(|at| (from + at, kind))
            })
            .min_by_key(|&(at, _)| at);
        let Some((open, kind)) = next else {
            break;
        };
        let (opening, closing) = kind.delimiters();
        let body = if kind == Section::Comment {
            Some(open + opening.len())
        } else {
            text[open..].find('>').map(|end| open + end + 1)
        };
        let Some(body) = body else {
            break;
        };
        let end = text[body..]
            .find(closing)
            .map_or(text.len(), |end| body + end);
        found.push((kind, body..end));
        from = (end + closing.len()).min(text.len());
    }
    found
}

/// The line (from 1) of a byte of a text.
pub(crate) fn line_of(text: &str, at: usize) -> usize {
    text[..at].bytes().filter(|byte| *byte == b'\n').count() + 1
}

/// Every production file of the web app; one deleted that git still lists is none.
///
/// # Errors
///
/// Fails if git cannot list the files or a file cannot be read.
pub(crate) fn read(root: &Path) -> Result<Vec<WebSource>> {
    let manifest = format!("{APP}{MANIFEST}");
    let generated = generated(
        &std::fs::read_to_string(root.join(&manifest))
            .with_context(|| format!("reading {manifest}"))?,
    )
    .with_context(|| format!("reading the scripts of {manifest}"))?;
    let mut sources = Vec::new();
    for file in names::tracked_files(root)? {
        let code = [".ts", ".svelte", ".js"]
            .iter()
            .any(|extension| file.ends_with(extension));
        if !file.starts_with(SOURCES) || !code || generated.contains(&file) {
            continue;
        }
        match std::fs::read_to_string(root.join(&file)) {
            Ok(text) => sources.push(WebSource { file, text }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("reading {file}")),
        }
    }
    Ok(sources)
}

/// The files, from the workspace root, that the scripts of the web app's
/// `package.json` write: the word after `-o` or `--output`.
///
/// # Errors
///
/// Fails if the manifest is not JSON with `scripts` of text.
pub(crate) fn generated(manifest: &str) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        scripts: std::collections::BTreeMap<String, String>,
    }
    let manifest: Manifest = serde_json::from_str(manifest)?;
    let mut files: Vec<String> = manifest
        .scripts
        .values()
        .flat_map(|script| {
            let words: Vec<&str> = script.split_whitespace().collect();
            words
                .windows(2)
                .filter(|pair| OUTPUT_FLAGS.contains(&pair[0]))
                .map(|pair| format!("{APP}{}", pair[1].trim_start_matches("./")))
                .collect::<Vec<_>>()
        })
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}

/// A comment of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Comment {
    /// The line of its start, from 1 within the script.
    pub(crate) line: usize,
    /// Its text, without `//`, `/*` and `*/`.
    pub(crate) text: String,
    /// Whether it is alone on its line, not after code.
    pub(crate) alone: bool,
    /// Whether it goes on a comment alone on the lines above: not the first of a block.
    pub(crate) goes_on: bool,
}

/// A script with the insides of its strings, templates, regular expressions and
/// comments blanked, and its comments.
#[derive(Debug)]
pub(crate) struct Lexed {
    /// The script, byte for byte and line for line, with spaces for what is not code.
    pub(crate) masked: String,
    pub(crate) comments: Vec<Comment>,
    /// The regular expressions: the byte of the opening `/` and the byte after the flags.
    pub(crate) regexes: Vec<(usize, usize)>,
}

/// What the lexer is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Code,
    /// A template's text; the code of its `${…}` is code with its own braces.
    Template,
}

/// Lexes a script of TypeScript.
pub(crate) fn lex(code: &str) -> Lexed {
    let bytes = code.as_bytes();
    let mut masked = bytes.to_vec();
    let mut comments: Vec<Comment> = Vec::new();
    let mut regexes = Vec::new();
    // The open templates, with the depth of braces of their `${…}`.
    let mut templates: Vec<usize> = Vec::new();
    let mut state = State::Code;
    let mut before = Before::default();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if state == State::Template {
            let end = template_text_end(bytes, at);
            blank(&mut masked, at, end);
            if bytes.get(end) == Some(&b'`') {
                templates.pop();
                at = end + 1;
                before.punct(b'`');
            } else {
                // `${`: code until its closing brace.
                at = end + 2;
                before.punct(b'{');
            }
            state = State::Code;
            continue;
        }
        match byte {
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                let end = code[at..].find('\n').map_or(code.len(), |end| at + end);
                push_comment(&mut comments, code, at, &code[at + 2..end]);
                blank(&mut masked, at, end);
                at = end;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let end = code[at + 2..]
                    .find("*/")
                    .map_or(code.len(), |end| at + 2 + end);
                push_comment(&mut comments, code, at, &code[at + 2..end]);
                let close = (end + 2).min(code.len());
                blank(&mut masked, at, close);
                at = close;
            }
            b'\'' | b'"' => {
                let end = string_end(bytes, at);
                blank(&mut masked, at + 1, end.saturating_sub(1).max(at + 1));
                at = end;
                before.punct(byte);
            }
            b'`' => {
                templates.push(0);
                at += 1;
                state = State::Template;
            }
            b'/' if before.opens_regex(bytes) => {
                let end = regex_end(bytes, at);
                regexes.push((at, end));
                blank(&mut masked, at + 1, end.saturating_sub(1).max(at + 1));
                at = end;
                before.punct(b'/');
            }
            b'{' => {
                if let Some(depth) = templates.last_mut() {
                    *depth += 1;
                }
                at += 1;
                before.punct(byte);
            }
            b'}' => {
                match templates.last_mut() {
                    Some(0) => state = State::Template,
                    Some(depth) => *depth -= 1,
                    None => {}
                }
                at += 1;
                before.punct(byte);
            }
            _ if is_name(byte) => {
                let end = bytes[at..]
                    .iter()
                    .position(|&next| !is_name(next))
                    .map_or(bytes.len(), |length| at + length);
                before.word(bytes, at, end);
                at = end;
            }
            _ => {
                if !byte.is_ascii_whitespace() {
                    before.punct(byte);
                }
                at += 1;
            }
        }
    }
    Lexed {
        masked: String::from_utf8_lossy(&masked).into_owned(),
        comments,
        regexes,
    }
}

/// Spaces for the bytes from `start` to `end`, but line breaks.
fn blank(masked: &mut [u8], start: usize, end: usize) {
    let end = end.min(masked.len());
    for byte in &mut masked[start..end] {
        if *byte != b'\n' {
            *byte = b' ';
        }
    }
}

fn push_comment(comments: &mut Vec<Comment>, code: &str, at: usize, text: &str) {
    let line = line_of(code, at);
    let alone = code[..at]
        .rsplit('\n')
        .next()
        .is_some_and(|before| before.trim().is_empty());
    let goes_on = alone
        && comments
            .last()
            .is_some_and(|last| last.alone && last.line + last.text.lines().count().max(1) == line);
    comments.push(Comment {
        line,
        text: text.to_owned(),
        alone,
        goes_on,
    });
}

/// Where a quoted string that starts at `at` ends: after its closing quote, or at the
/// end of its line.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let quote = bytes[at];
    let mut next = at + 1;
    while let Some(&byte) = bytes.get(next) {
        match byte {
            b'\\' => next += 2,
            b'\n' => return next,
            _ if byte == quote => return next + 1,
            _ => next += 1,
        }
    }
    bytes.len()
}

/// Where the text of a template that goes on at `at` ends: at its closing backtick or
/// at the `$` of a `${`.
fn template_text_end(bytes: &[u8], at: usize) -> usize {
    let mut next = at;
    while let Some(&byte) = bytes.get(next) {
        match byte {
            b'\\' => next += 2,
            b'`' => return next,
            b'$' if bytes.get(next + 1) == Some(&b'{') => return next,
            _ => next += 1,
        }
    }
    bytes.len()
}

#[cfg(test)]
mod tests;

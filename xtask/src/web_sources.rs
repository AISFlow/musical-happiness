//! The production code of the web app, read for the guards: the TypeScript and Svelte
//! files git tracks under `apps/web/src`, but those a generator writes: the files a
//! script of `apps/web/package.json` names after `-o` (`api:types` writes
//! `src/lib/api/contract.ts`). Tests, stories and tools live outside `src`.
//!
//! The code is lexed just enough to tell code from what is not: [`lex`] blanks the
//! insides of strings, templates, regular expressions and comments, so that a guard that
//! looks for braces or calls in [`Lexed::masked`] is not misled by text.

use std::path::Path;

use anyhow::{Context as _, Result};

use crate::names;

/// The directory of the web app's code, from the workspace root.
const SOURCES: &str = "apps/web/src/";

/// The web app, from the workspace root, and its manifest there.
const APP: &str = "apps/web/";
const MANIFEST: &str = "package.json";

/// The words that, after a script's generator, name the file it writes.
const OUTPUT_FLAGS: [&str; 2] = ["-o", "--output"];

/// The keywords after which a `/` starts a regular expression, not a division. `of` is
/// not one, for it is also a variable's name (`of / 2`): only the `of` of a `for … of`
/// header is ([`Before::opens_regex`]). `await` and `yield` are reserved in the modules
/// of `src`.
const REGEX_AFTER: [&str; 13] = [
    "return",
    "typeof",
    "instanceof",
    "in",
    "new",
    "delete",
    "void",
    "throw",
    "case",
    "do",
    "else",
    "yield",
    "await",
];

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
        self.bodies("script")
            .into_iter()
            .map(|body| (line_of(&self.text, body.start), &self.text[body]))
            .collect()
    }

    /// The bodies of the file's `<tag …>…</tag>` elements, as byte ranges.
    fn bodies(&self, tag: &str) -> Vec<std::ops::Range<usize>> {
        let (open_tag, close_tag) = (format!("<{tag}"), format!("</{tag}>"));
        let mut bodies = Vec::new();
        let mut rest = 0;
        while let Some(open) = self.text[rest..].find(&open_tag) {
            let open = rest + open;
            let Some(body) = self.text[open..].find('>').map(|end| open + end + 1) else {
                break;
            };
            let end = self.text[body..]
                .find(&close_tag)
                .map_or(self.text.len(), |end| body + end);
            bodies.push(body..end);
            rest = end;
        }
        bodies
    }

    /// The comments of the file's markup, `<!-- … -->`, with their lines: outside its
    /// `<script>` and `<style>` blocks, where `<!--` is text of the code.
    pub(crate) fn markup_comments(&self) -> Vec<(usize, &str)> {
        if !self.file.ends_with(".svelte") {
            return Vec::new();
        }
        let mut code = self.bodies("script");
        code.extend(self.bodies("style"));
        let mut comments = Vec::new();
        let mut rest = 0;
        while let Some(open) = self.text[rest..].find("<!--") {
            let open = rest + open;
            if let Some(block) = code.iter().find(|block| block.contains(&open)) {
                rest = block.end;
                continue;
            }
            let start = open + 4;
            let end = self.text[start..]
                .find("-->")
                .map_or(self.text.len(), |end| start + end);
            comments.push((line_of(&self.text, start), &self.text[start..end]));
            rest = end;
        }
        comments
    }
}

/// The line (from 1) of a byte of a text.
pub(crate) fn line_of(text: &str, at: usize) -> usize {
    text[..at].bytes().filter(|byte| *byte == b'\n').count() + 1
}

/// Every production file of the web app.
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
        let text =
            std::fs::read_to_string(root.join(&file)).with_context(|| format!("reading {file}"))?;
        sources.push(WebSource { file, text });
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

/// Whether a `/` after `last` starts a regular expression rather than divides.
fn starts_expression(last: u8) -> bool {
    !(last.is_ascii_alphanumeric()
        || matches!(last, b')' | b']' | b'}' | b'_' | b'$' | b'\'' | b'"' | b'`'))
}

/// Whether `byte` is of a name: ASCII letters and digits, `_`, `$`, and every byte of
/// a character beyond ASCII (`값`).
fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$') || !byte.is_ascii()
}

/// What the code read so far says of a `/` that comes next, read forward with it, so
/// that a string, a comment or a template is never taken for code.
#[derive(Default)]
struct Before {
    /// The last byte of code: not of white space or a comment; 0 before any, where a
    /// `/` starts an expression as after an operator.
    last: u8,
    /// The word the code ends with, if it ends with one.
    word: Option<Word>,
    /// Whether that word is `for`, or `await` after one: a `(` next opens its header.
    for_next: bool,
    /// How many parentheses are open.
    depth: usize,
    /// The `for (…)` headers open, by the depth inside their parenthesis, each with
    /// whether a `;` there has made it a counting `for`.
    headers: Vec<(usize, bool)>,
}

/// A word of the code: where it is, whether a `.` comes before it (a property,
/// `x.in`), and whether a name or a pattern bound comes before it (`x`, `]`, `}`).
struct Word {
    start: usize,
    end: usize,
    after_dot: bool,
    after_name: bool,
}

impl Before {
    /// The word of the code from `start` to `end`.
    fn word(&mut self, bytes: &[u8], start: usize, end: usize) {
        let word = Word {
            start,
            end,
            after_dot: self.last == b'.',
            after_name: is_name(self.last) || matches!(self.last, b']' | b'}'),
        };
        let text = &bytes[start..end];
        self.for_next = !word.after_dot && (text == b"for" || text == b"await" && self.for_next);
        self.word = Some(word);
        self.last = bytes[end - 1];
    }

    /// A byte of code that is neither a name's nor white space.
    fn punct(&mut self, byte: u8) {
        match byte {
            b'(' => {
                self.depth += 1;
                if self.for_next {
                    self.headers.push((self.depth, false));
                }
            }
            b')' => {
                if self
                    .headers
                    .last()
                    .is_some_and(|&(depth, _)| depth == self.depth)
                {
                    self.headers.pop();
                }
                self.depth = self.depth.saturating_sub(1);
            }
            b';' => {
                if let Some((depth, counting)) = self.headers.last_mut()
                    && *depth == self.depth
                {
                    *counting = true;
                }
            }
            _ => {}
        }
        self.word = None;
        self.for_next = false;
        self.last = byte;
    }

    /// Whether a `/` next starts a regular expression rather than divides: after a
    /// word, only after one of [`REGEX_AFTER`] that is no property, or after the `of`
    /// of a `for … of`, which follows the name or pattern bound in its header's own
    /// parenthesis, with no `;` before it there (`for (let i = of / 2; …)` divides).
    fn opens_regex(&self, bytes: &[u8]) -> bool {
        let Some(word) = &self.word else {
            return starts_expression(self.last);
        };
        let text = &bytes[word.start..word.end];
        !word.after_dot
            && (REGEX_AFTER.iter().any(|keyword| keyword.as_bytes() == text)
                || text == b"of"
                    && word.after_name
                    && self
                        .headers
                        .last()
                        .is_some_and(|&(depth, counting)| depth == self.depth && !counting))
    }
}

/// Where a regular expression that starts at `at` ends: after its flags.
fn regex_end(bytes: &[u8], at: usize) -> usize {
    let mut next = at + 1;
    let mut in_class = false;
    while let Some(&byte) = bytes.get(next) {
        match byte {
            b'\\' => next += 2,
            b'\n' => return next,
            b'[' => {
                in_class = true;
                next += 1;
            }
            b']' => {
                in_class = false;
                next += 1;
            }
            b'/' if !in_class => {
                next += 1;
                while bytes.get(next).is_some_and(u8::is_ascii_alphabetic) {
                    next += 1;
                }
                return next;
            }
            _ => next += 1,
        }
    }
    bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_templates_regexes_and_comments_are_blanked() {
        let code =
            "const a = 'x{'; // c {\nconst b = `t${ {k: 1}.k }{`;\nconst r = /}{/g; x / 2;\n";
        let lexed = lex(code);
        assert_eq!(lexed.masked.len(), code.len());
        assert_eq!(lexed.masked.lines().count(), code.lines().count());
        let braces: String = lexed.masked.chars().filter(|c| "{}".contains(*c)).collect();
        // The `{` of `${` and the braces of the object inside it are code.
        assert_eq!(braces, "{{}}", "{}", lexed.masked);
        assert_eq!(
            lexed.comments,
            [Comment {
                line: 1,
                text: " c {".to_owned(),
                alone: false,
                goes_on: false
            }]
        );
        assert!(lexed.masked.contains("x / 2"), "{}", lexed.masked);
    }

    #[test]
    fn a_comment_under_another_goes_on() {
        let lexed = lex("// one\n// two\nx; // three\n/* four\n five */\n");
        let goes_on: Vec<bool> = lexed.comments.iter().map(|c| c.goes_on).collect();
        assert_eq!(goes_on, [false, true, false, false]);
        assert_eq!(lexed.comments[3].line, 4);
    }

    #[test]
    fn the_scripts_and_markup_comments_of_svelte_are_found() {
        let source = WebSource {
            file: "apps/web/src/A.svelte".to_owned(),
            text: "<script lang=\"ts\">\nlet a = 1;\n</script>\n<!-- note -->\n<p>it's</p>\n"
                .to_owned(),
        };
        assert_eq!(source.scripts(), [(1, "\nlet a = 1;\n")]);
        assert_eq!(source.markup_comments(), [(4, " note ")]);
    }

    #[test]
    fn markup_comments_are_not_read_in_scripts_or_styles() {
        let source = WebSource {
            file: "apps/web/src/A.svelte".to_owned(),
            text: "<script lang=\"ts\">\nconst html = '<!-- in a string -->';\n</script>\n\
                   <style>\n  /* <!-- in a style --> */\n</style>\n<!-- markup -->\n"
                .to_owned(),
        };
        assert_eq!(source.markup_comments(), [(7, " markup ")]);
    }

    #[test]
    fn a_slash_after_a_keyword_starts_a_regular_expression() {
        let code = "function f(s) {\n  if (typeof /`/.test(s)) return /'/.test(s);\n  \
                    return returned / 2 / x.in / 3;\n}\nconst half = of / 2; // Now halves\n\
                    // after\n";
        let lexed = lex(code);
        assert_eq!(lexed.regexes.len(), 2, "{lexed:?}");
        let comments: Vec<(usize, &str)> = lexed
            .comments
            .iter()
            .map(|comment| (comment.line, comment.text.as_str()))
            .collect();
        assert_eq!(comments, [(5, " Now halves"), (6, " after")]);
    }

    #[test]
    fn the_of_of_a_for_of_starts_a_regular_expression_and_a_variable_of_divides() {
        for header in [
            "for (const x of /`/.exec(input) ?? []) {",
            "for (const x /* ( */ of /`/.exec(input) ?? []) {",
            "for (const [x = \"(\"] of /`/.exec(input) ?? []) {",
            "for (const 값 of /`/.exec(input) ?? []) {",
            "for await ([a, b] of /`/g.exec(s) ?? []) {",
        ] {
            let code = format!("{header}\n  try {{ run(); }} catch {{}}\n}}\n");
            let lexed = lex(&code);
            assert_eq!(lexed.regexes.len(), 1, "{header}: {lexed:?}");
            assert!(
                lexed.masked.contains("catch {}"),
                "{header}: {}",
                lexed.masked
            );
        }
        let code = "for (let i = of / 2; i < of / 3; i++) {}\nconst half = of / 2; // Now halves\n\
                    for (const x of xs) { y = x.of / 2; } // After\n";
        let lexed = lex(code);
        assert!(lexed.regexes.is_empty(), "{lexed:?}");
        let comments: Vec<(usize, &str)> = lexed
            .comments
            .iter()
            .map(|comment| (comment.line, comment.text.as_str()))
            .collect();
        assert_eq!(comments, [(2, " Now halves"), (3, " After")]);
    }

    #[test]
    fn the_generated_files_are_those_a_script_writes() {
        let manifest = r#"{"scripts": {
            "api:types": "openapi-typescript ../../contracts/openapi.json -o src/lib/api/contract.ts",
            "check": "openapi-typescript x.json -o ./src/lib/api/contract.ts --check && eslint .",
            "other": "tool --output src/gen.ts"
        }}"#;
        assert_eq!(
            generated(manifest).expect("the manifest reads"),
            ["apps/web/src/gen.ts", "apps/web/src/lib/api/contract.ts"]
        );
    }
}

//! `cargo xtask check`, in the step "layers": an engine, a handle or a collection held
//! in a `$state` that is not raw.
//!
//! Svelte's `$state(…)` proxies a plain object or array deeply, but leaves a class
//! instance as it is: a `Map`, a worker, a PDF's document or the HWP engine held in a
//! `$state` is not proxied, and what changes in it in place is not seen. Held in a plain
//! object of a `$state` (`$state({ engine, pages })`), the object around it is proxied at
//! every read. Such a handle is held with `$state.raw(…)`, which says it changes only by
//! assignment; a `Map` or `Set` the page reads as it changes is `svelte/reactivity`'s
//! `SvelteMap` or `SvelteSet`. The guard refuses a `$state` (with or without a type
//! argument) that holds one: a `new` of such a class as its argument, or a declaration
//! or type argument that names one.

use anyhow::Result;

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::web_sources::{self, WebSource};

pub(crate) const GUARD: Guard = Guard {
    name: "handles in a $state that is not raw",
    switch: Switch::On,
    fix: "hold an engine or a handle with `$state.raw(…)` and assign it anew when it \
          changes; a Map or Set the page reads as it changes is a SvelteMap or SvelteSet",
};

/// The classes whose instances are engines, handles or collections that change in place:
/// by the name the code writes, or the start of it (`Rhwp…`). A name that ends in
/// `Engine` or `Handle` is one as well.
const HEAVY: [&str; 17] = [
    "Map",
    "Set",
    "WeakMap",
    "WeakSet",
    "Worker",
    "SharedWorker",
    "WebSocket",
    "PDFDocumentProxy",
    "PDFPageProxy",
    "Rhwp",
    "AudioContext",
    "OffscreenCanvas",
    "ImageBitmap",
    "IntersectionObserver",
    "ResizeObserver",
    "MutationObserver",
    "AbortController",
];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let web = workspace.web()?;
    let places = web.iter().flat_map(source_places).collect();
    Ok((format!("{} web sources", web.len()), places))
}

/// The `$state`s of a web source, not raw, that hold a handle.
pub(crate) fn source_places(source: &WebSource) -> Vec<Place> {
    let mut places = Vec::new();
    for (first_line, script) in source.scripts() {
        let masked = web_sources::lex(script).masked;
        for (at, heavy) in unraw_states(&masked) {
            let line = first_line + web_sources::line_of(script, at) - 1;
            places.push(Place::new(
                &source.file,
                line,
                format!("a {heavy} in a $state that is not raw"),
            ));
        }
    }
    places
}

/// The byte of each `$state`, not raw, that holds a handle, with the handle's class.
fn unraw_states(masked: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    for (at, _) in masked.match_indices("$state") {
        let rest = &masked[at + "$state".len()..];
        // `$state.raw`, `$state.snapshot`, `$stateful`: not a `$state` of its own.
        if !rest.starts_with(['(', '<']) {
            continue;
        }
        let declared = declaration_type(&masked[..at]);
        let called = &rest[..call_end(rest)];
        // The argument's `new`, the type argument, and the declaration's type.
        let named = called
            .split_once('(')
            .map_or(called, |(type_argument, argument)| {
                if argument.trim_start().starts_with("new ") {
                    argument
                } else {
                    type_argument
                }
            });
        if let Some(heavy) = heavy_in(named).or_else(|| declared.and_then(heavy_in)) {
            found.push((at, heavy));
        }
    }
    found
}

/// Where the call that `rest` starts (`<…>(…)`) ends: after the `)` that closes its
/// argument, not at the statement's end, which may declare more; the end of `rest` if
/// it is not closed. A `<` or `>` counts in the type argument alone, not in the argument.
fn call_end(rest: &str) -> usize {
    let (mut angles, mut parens) = (0_usize, 0_usize);
    let mut before = ' ';
    for (at, c) in rest.char_indices() {
        match c {
            '<' if parens == 0 => angles += 1,
            '>' if parens == 0 && before != '=' => angles = angles.saturating_sub(1),
            '(' => parens += 1,
            ')' => {
                parens = parens.saturating_sub(1);
                if parens == 0 && angles == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        before = c;
    }
    rest.len()
}

/// The type of the declaration a `$state` at the end of `before` initializes: the text
/// between the name's `:` and the `=`, on the statement's line. Of a statement that
/// declares several (`let a: Set<string> = …, b = $state(0)`), that of the one at hand.
fn declaration_type(before: &str) -> Option<&str> {
    let statement = &before[before.rfind([';', '\n', '{', '}']).map_or(0, |end| end + 1)..];
    let (head, _) = statement.rsplit_once('=')?;
    let declarator = &head[last_parting_comma(head).map_or(0, |at| at + 1)..];
    declarator.split_once(':').map(|(_, declared)| declared)
}

/// Where the last `,` of `text` outside brackets is: the one that parts two declarators,
/// not one between a type's arguments (`Map<string, number>`) or a function's parameters.
/// Where a declarator's type is read (after its `:`, before its `=`), every `<` opens type
/// arguments, after a comment or a name in any script too; in an initializer one does
/// right after a name alone (`make<T>(`), where a comparison, as Prettier writes it,
/// follows a space. A `>` closes an open `<` alone, so not that of an arrow (`=>`) or of a
/// comparison, and a `)` or `]` closes what was left open inside it.
fn last_parting_comma(text: &str) -> Option<usize> {
    let (mut open, mut last, mut before) = (Vec::new(), None, ' ');
    let (mut typed, mut initialized) = (false, false);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map_or(' ', |&(_, after)| after);
        let named = before.is_alphanumeric() || matches!(before, '_' | '$');
        match c {
            '<' if named || (typed && !initialized) => open.push(c),
            '(' | '[' => open.push(c),
            '>' if before != '=' && open.last() == Some(&'<') => drop(open.pop()),
            ')' | ']' => while open.pop().is_some_and(|opened| opened == '<') {},
            ':' if open.is_empty() && !initialized => typed = true,
            // The `=` of the initializer: not that of `=>`, `==`, `!=`, `<=` or `>=`.
            '=' if open.is_empty()
                && !matches!(next, '>' | '=')
                && !matches!(before, '!' | '<' | '>' | '=') =>
            {
                initialized = true;
            }
            ',' if open.is_empty() => (last, typed, initialized) = (Some(at), false, false),
            _ => {}
        }
        before = c;
    }
    last
}

/// The first class `text` names as a word that is a handle: one of [`HEAVY`], or a name
/// that ends in `Engine` or `Handle`.
fn heavy_in(text: &str) -> Option<&str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .find(|word| {
            HEAVY.iter().any(|heavy| {
                *word == *heavy || (heavy.starts_with("Rhwp") && word.starts_with(heavy))
            }) || word.ends_with("Engine")
                || word.ends_with("Handle")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<String> {
        let source = WebSource {
            file: "apps/web/src/a.svelte.ts".to_owned(),
            text: text.to_owned(),
        };
        source_places(&source)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_handle_in_a_state_that_is_not_raw_is_refused() {
        for (text, heavy) in [
            ("let seen = $state(new Map());\n", "Map"),
            ("let ids = $state(new Set<string>());\n", "Set"),
            (
                "let doc: PDFDocumentProxy | null = $state(null);\n",
                "PDFDocumentProxy",
            ),
            (
                "let engine = $state<RhwpDocument | undefined>();\n",
                "RhwpDocument",
            ),
            (
                "let map = $state<LoadedMapEngine | undefined>();\n",
                "LoadedMapEngine",
            ),
            (
                "let h: RhwpHostHandle | undefined = $state();\n",
                "RhwpHostHandle",
            ),
            ("const w: Worker | null = $state(null);\n", "Worker"),
            ("let map = $state<Map<string, number>>(new Map());\n", "Map"),
            (
                "let n = 0, d: Map<string, number> | null = $state(null);\n",
                "Map",
            ),
            (
                "let n: number = $state(0), w: Worker | null = $state(null);\n",
                "Worker",
            ),
            (
                "let n = 0, w: Map /* key, then value */ <string, number> | null = $state(null);\n",
                "Map",
            ),
            (
                "let n = 0, m: 선택<string, number> | Worker = $state(null);\n",
                "Worker",
            ),
        ] {
            let places = found(text);
            assert_eq!(places.len(), 1, "{text}: {places:?}");
            assert!(
                places[0].starts_with("apps/web/src/a.svelte.ts:1: ")
                    && places[0].ends_with(&format!("a {heavy} in a $state that is not raw")),
                "{places:?}"
            );
        }
    }

    #[test]
    fn a_raw_state_and_plain_data_pass() {
        for text in [
            "let seen = $state.raw(new Map());\n",
            "let doc: PDFDocumentProxy | null = $state.raw(null);\n",
            "let count = $state(0);\nlet rows: Row[] = $state([]);\n",
            "let name: string = $state('Map');\n",
            "const copy = $state.snapshot(seen);\n",
            "// let seen = $state(new Map());\nconst a = 1;\n",
            "let mapped = $state(false);\nconst m = new Map();\n",
            "let value = $state(new Date()), lookup = new Map();\n",
            "let at = $state<(a: number) => Date>(() => new Date()), m = new Map();\n",
            "let seen: Set<string> = $state.raw(new Set()), count = $state(0);\n",
            "let a: Map<string, number> = $state.raw(new Map()), b: number = $state(0);\n",
            "let f: (s: Set<string>, n: number) => void = $state.raw(go), g = $state(1);\n",
            "let cache: Map<string, number> = makeCache(entries.length < 2), count = $state(0);\n",
            "let few: Set<string> = pick(n<2, a > b), count = $state(0);\n",
            "let few: Set<string> = ready ? a : b < c, count = $state(0);\n",
            "let 표: Map<string, number> = 만들기<string>(a, b), count = $state(0);\n",
        ] {
            assert_eq!(found(text), Vec::<String>::new(), "{text}");
        }
    }
}

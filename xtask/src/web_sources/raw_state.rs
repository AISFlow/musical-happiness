//! `cargo xtask check`, in the step "layers": a heavy handle held in a deep `$state`.
//!
//! Svelte's `$state(…)` proxies what it holds, deeply: every read of a field of a
//! `Map`, a worker, a PDF's document or the HWP engine goes through a proxy, and a class
//! instance's own methods see the proxy for `this`. Such a handle is held with
//! `$state.raw(…)`, which tracks only its assignment. The guard refuses a `$state` (with
//! or without a type argument) that holds one: a `new` of a heavy class as its argument,
//! or a declaration or type argument that names one.

use anyhow::Result;

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::web_sources::{self, WebSource};

pub(crate) const GUARD: Guard = Guard {
    name: "heavy handles in a deep $state",
    switch: Switch::Off,
    fix: "hold an engine, a handle or a collection the code changes in place with \
          `$state.raw(…)` and assign it anew to tell Svelte it changed",
};

/// The classes whose instances are engines or handles, or collections a deep proxy
/// would wrap at every read: by the name the code writes, or the start of it.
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

/// The deep `$state`s of a web source that hold a heavy handle.
pub(crate) fn source_places(source: &WebSource) -> Vec<Place> {
    let mut places = Vec::new();
    for (first_line, script) in source.scripts() {
        let masked = web_sources::lex(script).masked;
        for (at, heavy) in deep_states(&masked) {
            let line = first_line + web_sources::line_of(script, at) - 1;
            places.push(Place::new(
                &source.file,
                line,
                format!("a {heavy} in a deep $state"),
            ));
        }
    }
    places
}

/// The byte of each `$state` that holds a heavy handle, with the handle's class.
fn deep_states(masked: &str) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    for (at, _) in masked.match_indices("$state") {
        let rest = &masked[at + "$state".len()..];
        // `$state.raw`, `$state.snapshot`, `$stateful`: not a deep state.
        if !rest.starts_with(['(', '<']) {
            continue;
        }
        let call_end = rest.find(';').map_or(rest.len(), |end| end);
        let declared = declaration_type(&masked[..at]);
        let called = &rest[..call_end];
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

/// The type of the declaration a `$state` at the end of `before` initializes: the text
/// between the name's `:` and the `=`, on the statement's line.
fn declaration_type(before: &str) -> Option<&str> {
    let statement = &before[before.rfind([';', '\n', '{', '}']).map_or(0, |end| end + 1)..];
    let (head, _) = statement.rsplit_once('=')?;
    head.split_once(':').map(|(_, declared)| declared)
}

/// The first heavy class `text` names as a word.
fn heavy_in(text: &str) -> Option<&'static str> {
    let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'));
    for word in words {
        if let Some(heavy) = HEAVY
            .iter()
            .find(|heavy| word == **heavy || (heavy.starts_with("Rhwp") && word.starts_with(**heavy)))
        {
            return Some(heavy);
        }
    }
    None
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
    fn a_heavy_handle_in_a_deep_state_is_refused() {
        for (text, heavy) in [
            ("let seen = $state(new Map());\n", "Map"),
            ("let ids = $state(new Set<string>());\n", "Set"),
            ("let doc: PDFDocumentProxy | null = $state(null);\n", "PDFDocumentProxy"),
            ("let engine = $state<RhwpDocument | undefined>();\n", "Rhwp"),
            ("const w: Worker | null = $state(null);\n", "Worker"),
            ("let map = $state<Map<string, number>>(new Map());\n", "Map"),
        ] {
            let places = found(text);
            assert_eq!(places.len(), 1, "{text}: {places:?}");
            assert!(
                places[0].starts_with("apps/web/src/a.svelte.ts:1: ")
                    && places[0].ends_with(&format!("a {heavy} in a deep $state")),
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
        ] {
            assert_eq!(found(text), Vec::<String>::new(), "{text}");
        }
    }
}

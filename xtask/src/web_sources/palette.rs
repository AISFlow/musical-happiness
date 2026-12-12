//! `cargo xtask check`, in the step "layers": colours a component writes itself.
//!
//! The web app's colours are tokens of its stylesheets (`var(--…)`), so that a theme
//! changes them in one place and dark and light stay apart. A component's `<style>` or
//! `style` attribute that writes a colour itself (a hex literal, `rgb(…)`, `hsl(…)` and
//! their kin with numbers) holds a colour no theme reaches. The guard refuses those in
//! the `.svelte` components: in their `<style>` blocks, and in their markup's `style`,
//! `style:…`, `fill`, `stroke`, `color` and `background` attributes. A `#…` in a
//! `url(…)` names an SVG element (`fill="url(#fade)"`): it is no colour.

use anyhow::Result;

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::web_sources::{self, WebSource};

pub(crate) const GUARD: Guard = Guard {
    name: "colours outside the design tokens",
    switch: Switch::On,
    fix: "use a colour token of the stylesheets (`var(--…)`), or add one there",
};

/// The colour functions whose arguments, when they are numbers, make an ad-hoc colour.
const FUNCTIONS: [&str; 7] = ["rgb(", "rgba(", "hsl(", "hsla(", "hwb(", "lab(", "oklch("];

/// The attributes of the markup whose values are styles or colours.
const ATTRIBUTES: [&str; 6] = [
    "style=",
    "style:",
    "fill=",
    "stroke=",
    "color=",
    "background=",
];

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let web = workspace.web()?;
    let components: Vec<&WebSource> = web.iter().filter(|s| s.file.ends_with(".svelte")).collect();
    let places = components.iter().flat_map(|s| source_places(s)).collect();
    Ok((format!("{} components", components.len()), places))
}

/// The colours a component writes itself.
pub(crate) fn source_places(source: &WebSource) -> Vec<Place> {
    let mut places = Vec::new();
    let mut found = |at: usize, colour: &str| {
        let line = web_sources::line_of(&source.text, at);
        places.push(Place::new(
            &source.file,
            line,
            format!("the colour {colour}"),
        ));
    };
    for range in source.styles() {
        let css = blanked(&source.text[range.clone()], "/*", "*/");
        // A colour of a declaration: one a `{` follows first is in a selector (`#abc`).
        let declared = |at: &usize| {
            css[*at..]
                .find(['{', ';', '}'])
                .map(|end| &css[*at + end..])
        };
        for (at, colour) in colours(&css) {
            if !declared(&at).is_some_and(|rest| rest.starts_with('{')) {
                found(range.start + at, &colour);
            }
        }
    }
    for range in source.markup() {
        let markup = blanked(&source.text[range.clone()], "<!--", "-->");
        for (start, value) in attribute_values(&markup) {
            for (at, colour) in colours(value) {
                found(range.start + start + at, &colour);
            }
        }
    }
    places.sort();
    places
}

/// `text` with what is between `open` and `close` (comments) blanked, every byte kept in
/// its place.
fn blanked(text: &str, opening: &str, closing: &str) -> String {
    let mut text = text.to_owned();
    let mut from = 0;
    while let Some(open) = text[from..].find(opening).map(|at| from + at) {
        let close = text[open + opening.len()..]
            .find(closing)
            .map_or(text.len(), |at| open + opening.len() + at + closing.len());
        // A space for each byte, so that every byte after keeps its offset.
        let blank: String = text[open..close]
            .chars()
            .flat_map(|c| {
                let fill = if c == '\n' { '\n' } else { ' ' };
                std::iter::repeat_n(fill, c.len_utf8())
            })
            .collect();
        text.replace_range(open..close, &blank);
        from = close;
    }
    text
}

/// The values of the colour attributes of `markup`, with the byte each starts at.
fn attribute_values(markup: &str) -> Vec<(usize, &str)> {
    let mut values = Vec::new();
    for attribute in ATTRIBUTES {
        for (at, _) in markup.match_indices(attribute) {
            let before = markup[..at].chars().next_back();
            if !before.is_some_and(char::is_whitespace) {
                continue;
            }
            let mut rest = &markup[at + attribute.len()..];
            if attribute.ends_with(':') {
                // `style:name="…"`: a value of its own after its name, not the next one's.
                let after_name = rest.trim_start_matches(|c: char| {
                    c.is_ascii_alphanumeric() || c == '-' || c == '|'
                });
                let Some(value) = after_name.trim_start().strip_prefix('=') else {
                    continue;
                };
                rest = value.trim_start();
            }
            let Some(quote) = rest.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
                continue;
            };
            let start = markup.len() - rest.len() + 1;
            if let Some(end) = markup[start..].find(quote) {
                values.push((start, &markup[start..start + end]));
            }
        }
    }
    values
}

/// The colours `text` writes itself, with the byte each starts at.
fn colours(text: &str) -> Vec<(usize, String)> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for (at, _) in text.match_indices('#') {
        let digits = bytes[at + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count();
        let after = bytes.get(at + 1 + digits).copied();
        let before = at.checked_sub(1).map(|index| bytes[index]);
        let ends = !after.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        let starts = before.is_none_or(|byte| b" \t\n:(,'\"".contains(&byte));
        if matches!(digits, 3 | 4 | 6 | 8) && ends && starts && !references(text, at) {
            found.push((at, text[at..=at + digits].to_owned()));
        }
    }
    for function in FUNCTIONS {
        for (at, _) in text.match_indices(function) {
            let before = at.checked_sub(1).map(|index| bytes[index]);
            if before.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
                continue;
            }
            let arguments = text[at + function.len()..].split(')').next().unwrap_or("");
            if arguments
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit() || c == '.')
            {
                found.push((at, format!("{function}{arguments})")));
            }
        }
    }
    found.sort();
    found
}

/// Whether the `#` at `at` opens the argument of a `url(…)`, quoted or not and after any
/// of CSS's white space: there it names an element (`fill="url(#fade)"`,
/// `mask: url('#cut')`), not a colour.
fn references(text: &str, at: usize) -> bool {
    let opened = text[..at]
        .trim_end_matches([' ', '\t', '\n', '\r', '\x0c', '\'', '"'])
        .as_bytes();
    opened
        .len()
        .checked_sub(b"url(".len())
        .is_some_and(|start| opened[start..].eq_ignore_ascii_case(b"url("))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<String> {
        let source = WebSource {
            file: "apps/web/src/A.svelte".to_owned(),
            text: text.to_owned(),
        };
        source_places(&source)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_colour_a_component_writes_itself_is_refused() {
        let text = "<script>\n  let a = '#fff';\n</script>\n\
                    <div style=\"color: #1a2b3c\"></div>\n\
                    <svg><path fill=\"#ABC\" /></svg>\n\
                    <p style:background=\"rgb(10, 20, 30)\">x</p>\n\
                    <style>\n  .a { color: #12345678; }\n  .b { border: 1px solid hsl(200 50% 40%); }\n</style>\n";
        let places = found(text);
        let at: Vec<&str> = places
            .iter()
            .map(|p| p.split(": ").next().unwrap_or(""))
            .collect();
        assert_eq!(
            at,
            [
                "apps/web/src/A.svelte:4",
                "apps/web/src/A.svelte:5",
                "apps/web/src/A.svelte:6",
                "apps/web/src/A.svelte:8",
                "apps/web/src/A.svelte:9",
            ],
            "{places:#?}"
        );
        assert!(places[0].ends_with("the colour #1a2b3c"), "{places:?}");
        assert!(
            places[2].ends_with("the colour rgb(10, 20, 30)"),
            "{places:?}"
        );
        let after_korean =
            "<p>가나다</p>\n<style>\n  /* 색 → 토큰 … */\n  .a { color: #abcdef; }\n</style>\n";
        assert_eq!(
            found(after_korean),
            ["apps/web/src/A.svelte:4: the colour #abcdef"],
            "a comment of characters wider than a byte keeps the lines after it"
        );
        let beside = "<!-- a note -->\n<div style:color = \"#abc\"></div>\n\
                      <style>\n  #abc { color: #fed; }\n</style>\n";
        assert_eq!(
            found(beside),
            [
                "apps/web/src/A.svelte:2: the colour #abc",
                "apps/web/src/A.svelte:4: the colour #fed"
            ],
            "a value of its own, and a declaration after a selector, are read"
        );
    }

    #[test]
    fn tokens_anchors_and_comments_pass() {
        for text in [
            "<div style=\"color: var(--text-muted)\"></div>\n",
            "<a href=\"#top\">up</a><a href=\"#add\">add</a>\n",
            "<style>\n  /* was #fff */\n  .a { color: var(--fg); }\n  #main { color: rgb(var(--rgb)); }\n</style>\n",
            "<style>\n  /* 색 → 토큰 … #fff */\n  .a { color: var(--fg); }\n</style>\n",
            "<style>\n  .a { background: color-mix(in srgb, var(--a) 50%, transparent); }\n</style>\n",
            "<div class=\"bg-surface\" data-id=\"#123abc-x\"></div>\n",
            "<style>\n  #abc { color: var(--fg); }\n  #abc, a:hover #def {\n    color: var(--fg);\n  }\n</style>\n",
            "<!-- <div style=\"color: #fff\"></div> -->\n<p>x</p>\n",
            "<div style:color data-note=\"#abc\"></div>\n",
            "<svg><rect fill=\"url(#abc)\" /><path stroke=\"url( '#fade' )\" /></svg>\n",
            "<style>\n  .a { mask: url(#cafe); filter: URL(\"#beef\"); }\n</style>\n",
        ] {
            assert_eq!(found(text), Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn a_colour_beside_an_svg_reference_is_refused() {
        let text = "<svg><rect fill=\"url(#abc) #fff\" /></svg>\n\
                    <style>\n  .a { background: url(#ace), linear-gradient(#123, var(--b)); }\n</style>\n";
        assert_eq!(
            found(text),
            [
                "apps/web/src/A.svelte:1: the colour #fff",
                "apps/web/src/A.svelte:3: the colour #123"
            ],
            "a paint's fallback and a gradient's stop are colours; the element referenced is not"
        );
    }

    #[test]
    fn a_reference_after_a_carriage_return_or_a_form_feed_is_no_colour() {
        let text = "<style>\r\n  .a { mask: url(\r\n '#abc'), linear-gradient(#fff, var(--b)); }\r\n\
                    \x20 .b { fill: url(\x0c#ace); }\r\n</style>\r\n";
        assert_eq!(
            found(text),
            ["apps/web/src/A.svelte:3: the colour #fff"],
            "CSS spaces a url( from its argument with any of its white space"
        );
    }
}

use std::time::{Duration, Instant};

use super::*;

/// What a probe that passes finds.
const NONE: [String; 0] = [];

fn rust(text: &str) -> Vec<String> {
    let source = Source::parse("crates/x/src/a.rs", vec!["x".to_owned()], text.to_owned())
        .expect("the probe parses");
    rust_places(&source)
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn web(text: &str) -> Vec<String> {
    let source = WebSource {
        file: "apps/web/src/a.ts".to_owned(),
        text: text.to_owned(),
    };
    web_places(&source)
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn markup_characters_and_entities_are_told() {
    for text in [
        "&",
        "<",
        "\"",
        "[<>&]",
        "[&<>\\\"]",
        "&amp;",
        "a &#39; b",
        "&lt;",
    ] {
        assert!(is_markup(text), "{text}");
    }
    for text in ["", "~", "/", " ", "[a-z]", "& b", "&;", "\\r\\n", "\\\\"] {
        assert!(!is_markup(text), "{text}");
    }
}

#[test]
fn a_rust_chain_that_escapes_markup_is_refused_once() {
    let found = rust(
        "fn escape(text: &str) -> String {\n    text.replace('&', \"&amp;\")\n        \
         .replace('<', \"&lt;\")\n        .replace('>', \"&gt;\")\n}\n",
    );
    assert_eq!(
        found,
        ["crates/x/src/a.rs:2: markup escaped by a chain of replace calls"]
    );
    assert_eq!(
        rust("fn a(s: &str) -> String { s.replace(\"&lt;\", \"<\").replacen(\"x\", \"y\", 1) }")
            .len(),
        1
    );
    assert_eq!(
        rust("fn a(h: &str) -> String { format!(\"<{}>\", h.replace('<', \"\\\\<\").replace('>', \"\\\\>\")) }")
            .len(),
        1,
        "a chain in the arguments of a macro"
    );
}

#[test]
fn other_rust_replaces_pass() {
    for text in [
        "fn a(s: &str) -> String { s.replace('~', \"~0\").replace('/', \"~1\") }",
        "fn a(s: &str) -> String { s.replace('&', \"&amp;\") }",
        "fn a(s: &str) -> String { s.replace(\"\\r\\n\", \"\\r\").replace('\\n', \"\\r\") }",
        "#[cfg(test)]\nmod tests { fn a(s: &str) -> String { s.replace('<', \"&lt;\").replace('>', \"&gt;\") } }",
        "fn a(s: &str) -> String { s.replace('&', \" and \").replace('<', \" \") }",
    ] {
        assert_eq!(rust(text), NONE, "{text}");
    }
}

#[test]
fn a_web_chain_that_escapes_markup_is_refused() {
    let found = web(
        "export const escape = (text: string) =>\n  text\n    .replace(/&/g, '&amp;')\n    \
         .replace(/</g, '&lt;');\n",
    );
    assert_eq!(
        found,
        ["apps/web/src/a.ts:3: markup escaped by a chain of replace calls"]
    );
    assert_eq!(
        web("const a = b.replaceAll('&lt;', '<').replaceAll('&gt;', '>');\n").len(),
        1
    );
}

#[test]
fn a_web_regex_over_tags_is_refused() {
    let found = web("const body = /<body[^>]*>([\\s\\S]*)<\\/body>/i.exec(page);\n");
    assert_eq!(
        found,
        ["apps/web/src/a.ts:1: a regular expression reads markup"]
    );
    // Whatever may begin a tag after the `<`: a letter, `/`, `!`, `?`, or what may match one.
    for regex in [
        "/<[^>]+>/g",
        "/<\\/?\\w+/",
        "/<(script|style)/i",
        "/^<!--/",
        "/<\\/body>/",
        "/<[a-z][^>]*>/",
        "/<.*?>/",
        "/<?xml/",
        "/<\\p{L}/u",
        "/<[\\w-]+/",
        "/<[=/]/",
        "/<[=/",
        // White space first, as a reader of tags by hand lets come.
        "/<\\s*script/i",
        "/< *\\/?\\w/",
        "/<\\s{0,2}!--/",
        "/<\\s+\\/?div/",
        // What the check cannot read as text refuses: a range over letters or `/` and `?`,
        // a quantifier of the `<`, an escape of no digit, space or sign, a group, another
        // branch, a first character a quantifier may leave out.
        "/<[ -~]+>/",
        "/<[#-@]/",
        "/<+div/",
        "/<*script/i",
        "/<{1}script/",
        "/<\\bscript/i",
        "/<\\t*script/",
        "/<\\n?script/",
        "/<\\k<n>/",
        "/<$|<a/",
        "/a|<b/",
        "/<\\x73cript/",
        "/<\\u{73}cript/u",
        "/<(?:a|b)/",
        "/<[\\S]/",
        "/<[^=]/",
        "/<=?a/",
        "/<\\d*x/",
        "/<-{0,2}a/",
        "/<_x/",
        "/\\<div/",
        "/<:x/",
        "/<\u{e9}/",
        // A group or a lookaround that opens with `<` reads on as a bare `<`.
        "/(<)script/",
        "/(?<=<)script/",
        "/^(<)a/",
        "/(?:<div)/",
        "/(?<open><)\\w+/",
        "/((<))a/",
        "/(?:a|<b)/",
        "/(<)+script/",
        "/(?:x)?<a/",
        "/(?i:<script)/",
        "/(?=<)\\/?[a-z]/",
        "/(?#x)<a/",
        // A group after a `<` is text only where each of its branches is.
        "/<(a)/",
        "/<(?:=|a)/",
        "/<(=)?a/",
        "/<(?:\\d|)a/",
        "/<(?<=<)a/",
        "/<(?!\\/)\\w+/",
        // A lookaround takes nothing: what follows it begins the match.
        "/(?=<)<a/",
        "/(?<=\\s)<div/",
        "/(?=\\S)<a/",
        // A group repeated is read again after itself.
        "/(<|\\w)+/",
        "/(?:<|[a-z])*>/",
        "/(|<)+a/",
        // `\1` refers back to a group, and matches nothing before it is matched.
        "/^<\\1(a)/",
        // A space a class may match is passed over, as `\s` is.
        "/^<[\\s]+script/",
        "/<[ \\d]a/",
        // A class escape begins no range: `[\d-a]` holds `a`.
        "/^<[\\d-a]/",
    ] {
        assert_eq!(web(&format!("const r = {regex};\n")).len(), 1, "{regex}");
    }
}

#[test]
fn a_web_regex_of_a_lone_less_than_passes() {
    // A `<` before what no tag begins with is text: a sign, a digit, a space, another `<`, a
    // class of them, the end; once at least, whatever comes after.
    for regex in [
        "/</g",
        "/<=/",
        "/^<=?$/",
        "/<</",
        "/<\\d+/",
        "/< /",
        "/<\\s*$/",
        "/<-/",
        "/<[=>]/",
        "/<[\\d\\s]/",
        "/<\\s*=/",
        "/<\\|/",
        "/<[0-9]/",
        "/<\\$/",
        "/<\\./",
        "/<[-+]/",
        "/<\\s*\\d/",
        "/<|>/",
        "/<={1,2}a/",
        "/<[]a/",
        "/\\<=/",
        "/(<)/",
        "/(<|>)/",
        "/(<=)?x/",
        "/(?<lt><)=/",
        "/(<\\d)+/",
        "/(?<!<)\\w+/",
        "/(?!<)a/",
        "/(?:a)b/",
        "/<(-?\\d+)/",
        "/<(?:=|>)/",
        "/<(=)?=/",
        "/<(?=\\d)\\d/",
        "/^(<=|>=|<>|<|>|=)\\s*(-?\\d+(?:\\.\\d+)?(?:e[+-]?\\d+)?)$/i",
        "/(<=)+x/",
        "/(?=<=)<=/",
        "/<[\\s\\d]*=/",
        "/<[ -]/",
    ] {
        assert_eq!(web(&format!("const r = {regex};\n")), NONE, "{regex}");
    }
}

#[test]
fn a_regular_expression_too_complex_to_read_is_refused_at_once() {
    // Each `(…)+` is read on with itself once more, and each `(?:\d?)?` read with and
    // without what it may leave out: the reading doubles with each, and stops at the budget.
    let nested = format!("/{}a{}/", "(".repeat(30), ")+".repeat(30));
    let chained = format!("/<{}=/", "(?:\\d?)?".repeat(30));
    for regex in [nested, chained] {
        let begun = Instant::now();
        let found = web(&format!("const r = {regex};\n"));
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(1), "{regex}: {took:?}");
        assert_eq!(found.len(), 1, "{regex}");
        assert!(found[0].contains("too complex"), "{regex}: {found:?}");
    }
}

#[test]
fn other_web_code_passes() {
    for text in [
        "const a = b.replace(/\\s+/g, ' ').replace(/^-|-$/g, '');\n",
        "const a = b.replace(/&/g, '&amp;');\n",
        "const s = '/<a> .replace(\"&\", \"&amp;\").replace(\"<\", \"&lt;\")';\n",
        "// .replace('<', '&lt;').replace('>', '&gt;')\nconst a = x / 2 < y;\n",
        "const pointer = member.replaceAll('~', '~0').replaceAll('/', '~1');\n",
        "const key = name.replaceAll('&', ' and ').replace(/\\(kam\\)/g, ' ');\n",
        "const text = s.replace(/\\\\/g, '\\\\\\\\').replace(/;/g, '\\\\;');\n",
    ] {
        assert_eq!(web(text), NONE, "{text}");
    }
}

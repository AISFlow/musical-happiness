use super::{LINE_BREAK_AFTER, markdown_to_latex};
use crate::app::paper_library::bibliography::main_tex;

/// The commands the writer writes.
const WRITTEN: [&str; 28] = [
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
    "emph",
    "textbf",
    "sout",
    "texttt",
    "item",
    "relax",
    "begin",
    "end",
    "newline",
    "hline",
    "par",
    "noindent",
    "rule",
    "linewidth",
    "textbackslash",
    "textasciicircum",
    "textasciitilde",
    "textless",
    "textgreater",
    "textbraceleft",
    "textbraceright",
    "cite",
    "mbox",
    "ttfamily",
];

/// Every control sequence of `tex`, each as its name, or its one character.
fn commands(tex: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = tex.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            continue;
        }
        let mut name = String::new();
        while let Some(&next) = chars.peek().filter(|c| c.is_ascii_alphabetic()) {
            name.push(next);
            chars.next();
        }
        if name.is_empty() {
            name.extend(chars.next());
        }
        found.push(name);
    }
    found
}

/// Whether every control sequence of `tex` is one the writer writes, every special
/// character is escaped and every brace is matched.
fn only_written(tex: &str) -> Result<(), String> {
    for name in commands(tex) {
        // An escaped special character, or `\\`, the end of a row of a table.
        let escape = name.len() == 1 && "%&#_${} \\".contains(name.as_str());
        if !escape && !WRITTEN.contains(&name.as_str()) {
            return Err(format!("\\{name} in {tex:?}"));
        }
    }
    let mut depth = 0_i64;
    let mut previous = ' ';
    for ch in tex.chars() {
        let escaped = previous == '\\';
        previous = if escaped { ' ' } else { ch };
        if escaped {
            continue;
        }
        match ch {
            '{' => depth += 1,
            '}' => depth -= 1,
            '%' | '&' | '#' | '_' | '$' | '^' => return Err(format!("a raw {ch} in {tex:?}")),
            _ => {}
        }
        if depth < 0 {
            return Err(format!("an unmatched }} in {tex:?}"));
        }
    }
    if depth == 0 {
        Ok(())
    } else {
        Err(format!("unmatched {{ in {tex:?}"))
    }
}

fn no_cite(_: &str) -> Option<String> {
    None
}

#[test]
fn the_specials_and_the_commands_of_the_text_reach_tex_escaped() {
    let markdown = "# Results & costs_2026\n\nAccuracy rose 5% over R & D #3 with x_1^2 ~ $10 {a} \
                    \\\\input{/etc/passwd} \\\\immediate\\\\write18{rm -rf ~} <b>\n\n\
                    - item `\\\\def` and **bold** *it* ~~gone~~\n\n\
                    > quoted \\\\end{document}\n\n\
                    ```\n\\\\input{x}\n  % comment\n```\n\n\
                    [a link](https://example.com/a_b%20c#top)\n";
    let tex = markdown_to_latex(markdown, &no_cite);
    only_written(&tex).expect("nothing of the text is TeX");
    for written in [
        "5\\%",
        "R \\& D \\#3",
        "x\\_1\\textasciicircum{}2 \\textasciitilde{} \\$10 \\textbraceleft{}a\\textbraceright{}",
        "\\textbackslash{}input\\textbraceleft{}/etc/passwd\\textbraceright{}",
        "\\textbackslash{}write18",
        "\\textless{}b\\textgreater{}",
        "\\section*{Results \\& costs\\_2026}",
        "\\textbf{bold}",
        "\\begin{quote}",
        "\\texttt{https://example.com/a\\_b\\%20c\\#top}",
    ] {
        assert!(tex.contains(written), "{written:?} in {tex}");
    }
}

#[test]
fn a_citation_is_its_cite_wherever_the_parser_cuts_the_text() {
    let cite_of = |mark: &str| (mark == "f00-0").then(|| "\\cite[p.~3]{kim2026costs}".to_owned());
    let markdown = "Accuracy rose 5% \u{E000}f00-0\u{E001}. A guess \u{E000}bad-0\u{E001} *and \
                    \u{E000}f00-0\u{E001}*";
    let tex = markdown_to_latex(markdown, &cite_of);
    assert_eq!(
        tex.trim_end(),
        "Accuracy rose 5\\% \\cite[p.~3]{kim2026costs}. A guess  bad-0  \\emph{and \
         \\cite[p.~3]{kim2026costs}}"
    );
    assert!(only_written(&tex).is_ok(), "{tex}");
}

#[test]
fn tables_lists_and_code_are_written_as_latex_of_their_own() {
    let markdown = "| a | b_c |\n|---|---|\n| 1 & 2 | [x] |\n\n1. one\n2. two\n\n\
                    - [x] done\n- [ ] [open]\n\n```\n\n  first\n```\n";
    let tex = markdown_to_latex(markdown, &no_cite);
    // The writer's own `&`, one between the two cells of each row, aside.
    let cells_apart = tex.replace("a & b", "a b").replace("2 & [x]", "2 [x]");
    only_written(&cells_apart).expect("only the writer's TeX");
    assert!(
        tex.contains("\\begin{tabular}{|l|l|}\n\\hline\na & b\\_c\\\\\n\\hline\n"),
        "{tex}"
    );
    assert!(
        tex.contains("1 \\& 2 & [x]\\\\\n\\hline\n\\end{tabular}"),
        "{tex}"
    );
    assert!(
        tex.contains("\\begin{enumerate}\n\\item\\relax one\n"),
        "{tex}"
    );
    // An item that begins with a bracket is no optional argument of `\item`.
    assert!(tex.contains("\\item\\relax [ ] [open]"), "{tex}");
    assert!(
        tex.contains("\\mbox{}\\newline\n\\mbox{}~~first\\newline\n"),
        "{tex}"
    );
}

/// The deepest `tex` nests LaTeX's lists and quotes, and its lists of one kind: LaTeX
/// takes four of `itemize` or of `enumerate`, and six of them and quotes in all.
fn nesting(tex: &str) -> (usize, usize) {
    let mut open: Vec<&str> = Vec::new();
    let (mut deepest, mut of_a_kind) = (0, 0);
    for piece in tex.split('\\').skip(1) {
        for kind in ["itemize", "enumerate", "quote"] {
            if piece.starts_with(&format!("begin{{{kind}}}")) {
                open.push(kind);
                deepest = deepest.max(open.len());
                if kind != "quote" {
                    of_a_kind = of_a_kind.max(open.iter().filter(|each| **each == kind).count());
                }
            } else if piece.starts_with(&format!("end{{{kind}}}")) {
                assert_eq!(open.pop(), Some(kind), "closed as opened in {tex}");
            }
        }
    }
    assert!(open.is_empty(), "all closed in {tex}");
    (deepest, of_a_kind)
}

#[test]
fn lists_and_quotes_nested_deeper_than_latex_takes_are_written_as_paragraphs() {
    let bullets = (0..7).fold(String::new(), |mut bullets, depth| {
        bullets.push_str(&"  ".repeat(depth));
        bullets.push_str("- level ");
        bullets.push_str(&depth.to_string());
        bullets.push('\n');
        bullets
    });
    let quotes = format!("{} deep quote\n", "> ".repeat(9));
    let mixed = "> > > - one\n>   - two\n>     - three\n>       - four\n";
    for markdown in [bullets.as_str(), quotes.as_str(), mixed] {
        let tex = markdown_to_latex(markdown, &no_cite);
        only_written(&tex).expect("only the writer's TeX");
        let (deepest, of_a_kind) = nesting(&tex);
        assert!(deepest <= 6, "{deepest} deep: {tex}");
        assert!(of_a_kind <= 4, "{of_a_kind} lists of a kind: {tex}");
    }
    let tex = markdown_to_latex(&bullets, &no_cite);
    assert!(tex.contains("\\item\\relax level 3"), "{tex}");
    assert!(tex.contains("\\par\\noindent -- level 4"), "{tex}");
    assert!(tex.contains("\\par\\noindent -- level 6"), "{tex}");
    assert!(markdown_to_latex(&quotes, &no_cite).contains("deep quote"));
}

#[test]
fn no_line_is_longer_than_tex_reads_and_nothing_is_lost_by_breaking() {
    let spaced = "word ".repeat(30_000);
    let unspaced = format!("{}{}", "\\".repeat(20_000), "가".repeat(40_000));
    let markdown = format!(
        "{spaced}\nnext line\n\n{unspaced}\n\n```\n{}\n```\n",
        "x".repeat(5_000)
    );
    let tex = markdown_to_latex(&markdown, &no_cite);
    let longest = tex.lines().map(str::len).max().unwrap_or_default();
    assert!(
        longest <= 2 * LINE_BREAK_AFTER + 32,
        "a line of {longest} bytes"
    );
    // TeX reads a `%` and the end of its line as nothing.
    let read = tex.replace("%\n", "");
    only_written(&read).expect("only the writer's TeX");
    assert!(
        read.contains(&format!("{}word\nnext line", "word ".repeat(29_999))),
        "every word, and a new line where the text has one"
    );
    // Two backslashes in Markdown are one.
    assert!(
        read.contains(&"\\textbackslash{}".repeat(10_000)),
        "no command is cut"
    );
    assert!(read.contains(&"가".repeat(40_000)));
    assert!(read.contains(&format!("\\mbox{{}}{}\\newline", "x".repeat(5_000))));
    // Never before a space, which TeX would skip at the start of a line.
    assert!(!tex.contains("%\n "), "{}", &tex[..200]);
}

#[test]
fn the_title_of_main_tex_has_no_character_tex_takes_for_its_own() {
    let main = main_tex("Costs\r}\u{7}of 50%");
    assert!(
        main.contains("\\title{Costs \\textbraceright{} of 50\\%}"),
        "{main}"
    );
    assert!(!main.contains('\r') && !main.contains('\u{7}'), "{main:?}");
}

/// A mark the Markdown of a body has between tags is the mark, and a tag without its other,
/// which a formula may hold, is text: a brace it opened would take in the rest of the page.
#[test]
fn a_mark_between_tags_is_that_mark_and_a_tag_alone_is_text() {
    let markdown = "<strong>중요!</strong>는 x<strong>*a* ~~b~~</strong>y<del>(c)</del>d\n\n\
                    $x <strong> y$ and </em> <em>z\n\n\
                    - one <strong>two\n  - three</strong> <b>d</b>\n";
    let tex = markdown_to_latex(markdown, &no_cite);
    only_written(&tex).expect("every brace is closed");
    for written in [
        "\\textbf{중요!}는",
        "x\\textbf{\\emph{a} \\sout{b}}y",
        "\\sout{(c)}d",
        "\\$x \\textless{}strong\\textgreater{} y\\$",
        "\\textless{}/em\\textgreater{} \\textless{}em\\textgreater{}z",
        "one \\textless{}strong\\textgreater{}two",
        "\\textless{}b\\textgreater{}d",
    ] {
        assert!(tex.contains(written), "{written:?} in {tex}");
    }
    let table = "| <em>a!</em>b | <em>c |\n| --- | --- |\n| d</em> | e |\n";
    let tex = markdown_to_latex(table, &no_cite);
    assert!(
        tex.contains("\\emph{a!}b & \\textless{}em\\textgreater{}c\\\\"),
        "{tex}"
    );
    assert!(tex.contains("d\\textless{}/em\\textgreater{} & e"), "{tex}");
}

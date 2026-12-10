use super::markdown_to_latex;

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
